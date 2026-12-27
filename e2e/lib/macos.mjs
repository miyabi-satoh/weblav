// macOS の自動の確認 (`just macos-check-vm`) の土台。OS とつながる所 (メニューバー・フォルダー選択の窓・ログイン項目・
// ごみ箱・mDNS の名前) を、確かめ用の WebLAV Check.app で動かして読む (→ e2e/README.md「macOS の確認」)。
//
// メニューバーと窓はアクセシビリティの API (AXUIElement) を `osascript` の JXA から直に呼んで扱う。System Events からは
// WebLAV の窓が見えない (アイコンを押しても届かない)。キーは System Events で送る。VM のゲストエージェントに、アクセシビリティの許可が要る。
//
// 別の束・コンテナ・登録・ポートで動かす。常用の WebLAV は止めず、そのデータや登録にも触れない。
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import { callWithLimit } from './macos-call.mjs';
import {
	AX_IMPORTS,
	axGet,
	BRING_FRONT,
	GO_TO_PATH,
	OPEN_WITH,
	WINDOW_LIST
} from './macos-jxa.mjs';

import {
	runSql as runSqlOn,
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
	waitExit,
	waitFor,
	evidenceWriter
} from './common.mjs';

export {
	assertMissing,
	entryNames,
	occupyPort,
	sleep,
	waitExit,
	waitFor,
	weblavPids
} from './common.mjs';

const execFileAsync = promisify(execFile);

// パス・名前・識別子は scripts/bundle-mac.mjs と揃える。撮影 (../macos-vm/scenes.mjs) では、配るものと同じ名前の束を使う
const CAPTURE_APP = process.env.WEBLAV_E2E_APP;
export const APP_NAME = CAPTURE_APP ? 'WebLAV' : 'WebLAV Check';
export const APP =
	CAPTURE_APP ??
	fileURLToPath(new URL('../../target/release/bundle-check/WebLAV%20Check.app', import.meta.url));
// サンドボックスのコンテナは識別子で分かれるので、常用の WebLAV のデータには触れない
export const CONTAINER = path.join(
	os.homedir(),
	'Library',
	'Containers',
	CAPTURE_APP ? 'com.amiiby.weblav' : 'com.amiiby.weblav.macos-check',
	'Data'
);
export const HOME = path.join(CONTAINER, 'weblav-e2e');
const DATABASE = path.join(HOME, 'weblav.db');
// 常用のもの (既定 8370) とぶつからない番号
export const PORT = 18370;
// このコンピューターのユーザーの名前 (macOS のログイン名) と重ならない名前。VM のログイン名は admin
const ADMIN_USERNAME = 'e2e-admin';

/** 共有にするフォルダーを、毎回新しく作る。窓で選んだ場所はサンドボックスの外でも読み書きできる */
export async function workDir(name) {
	return fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), `weblav-e2e-${name}-`));
}

/**
 * JXA を流して、返した値 (JSON にできるもの) を受け取る。`args` は台本の中で `args` として読める。
 * `run` は `osascript` の呼び方。ふつうは上限を過ぎると画面が止まっていないかを確かめる (`callWithLimit`)
 */
export async function jxa(body, args = {}, { timeout, run = callWithLimit } = {}) {
	const script = `function run(argv) { const args = JSON.parse(argv[0]); const result = (() => { ${body} })(); return JSON.stringify(result === undefined ? null : result); }`;
	const { stdout } = await run(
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
${AX_IMPORTS}
${axGet('axGet')}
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
${BRING_FRONT}
	const itemState = (m) => ({ title: axStr(m, 'AXTitle') ?? '', enabled: axBool(m, 'AXEnabled'), checked: (axStr(m, 'AXMenuItemMarkChar') ?? '') !== '' });
	const dialog = () => { const wins = axGet(app, 'AXWindows'); for (let i = 0; wins && i < wins.count; i++) { const w = wins.objectAtIndex(i); if (axStr(w, 'AXSubrole') === 'AXDialog') return w; } return null; };
	// 窓がキーを受ける状態か。WebLAV が前面のアプリになっても、窓が前面の窓になるまで少しかかる
	const dialogReady = () => { const focused = axGet(app, 'AXFocusedWindow'); return isFront() && focused !== null && axStr(focused, 'AXSubrole') === 'AXDialog'; };
	const focusState = () => { const focused = axGet(app, 'AXFocusedWindow'); return 'front=' + frontPid() + ' focused=' + (focused ? axStr(focused, 'AXSubrole') + '/' + axStr(focused, 'AXTitle') : 'none'); };
	const bringDialogFront = () => {
		for (let i = 0; i < 50 && !dialogReady(); i++) {
			if (i % 10 === 0) {
				activate();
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
		`${WINDOW_LIST}
	return windowList().filter((w) => w.kCGWindowOwnerPID === args.pid && w.kCGWindowLayer === 0).length;`,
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
	return menuItems().map(itemState);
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
	return sub ? axKids(sub).map(itemState) : [];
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

/**
 * ほかのアプリ (Finder) を前面にする。ブラウザーで操作している状態の代わり。
 * ADR: Finder に直に頼まず System Events で前に出す。Finder を操作する許可 (オートメーション) を別に取らなくて済むため
 */
export function activateFinder() {
	return jxa(
		`Application('System Events').processes.byName('Finder').frontmost = true; delay(0.5); return true;`
	);
}

// フォルダー選択の窓が閉じなかったときに、原因をたどるための記録 (`chooseInDialog` の中で使う)。
// 記録のために次のキーが遅れないよう、読む時間に上限 (`limit`、ミリ秒) を付ける。要素の属性を1つ読むごとに見て、過ぎたら残りを読まずに
// 「読めず」と書く。`dialog()` と `frontPid()` は途中では打ち切らず、かかった時間だけを上限に数える。
// ADR: 1回の呼び出しを短く打ち切る設定 (AXUIElementSetMessagingTimeout) は使わない。全体や app に付けると、窓が閉じたかを見る dialog() も
// 短く打ち切られて null を返し、「閉じた」と取り違えやすくなる。要素ごとに付けるなら、読む要素のすべてに要る。
// このため、1回の呼び出しが長くかかると、その分は上限を超える
const PANEL_STATE = `
	// Return を打ち始めた時刻と、打つ呼び出しが戻るまでの時間 (ミリ秒)
	const sent = { navigate: null, choose: null };
	const took = { navigate: null, choose: null };
	const since = (time) => [['移動', sent.navigate], ['選ぶ', sent.choose]].filter(([, at]) => at !== null).map(([name, at]) => name + 'の Return から ' + (time - at) + 'ms').join('、') || 'Return の前';
	const reader = (limit) => {
		const started = Date.now();
		let cut = false;
		const within = (read, otherwise) => {
			if (!cut && Date.now() - started > limit) cut = true;
			return cut ? otherwise : read();
		};
		return {
			started,
			isCut: () => cut,
			get: (el, name) => within(() => axGet(el, name), null),
			str: (el, name) => within(() => axStr(el, name), null),
			bool: (el, name) => within(() => axBool(el, name), null),
			kids: (el) => within(() => axKids(el), [])
		};
	};
	// 「フォルダへ移動」のシートが出ているかと、窓の今の場所 (AXPopUpButton)。シートは窓の直下、場所は窓の直下か1つ下にある
	const place = (r, panel) => {
		const kids = r.kids(panel).map((el) => ({ el, role: r.str(el, 'AXRole') }));
		const sheet = kids.some(({ role }) => role === 'AXSheet') ? 'あり' : r.isCut() ? '読めず' : 'なし';
		const isPopUp = (el) => r.str(el, 'AXRole') === 'AXPopUpButton';
		let popUp = kids.find(({ role }) => role === 'AXPopUpButton')?.el;
		for (const { el, role } of kids) if (!popUp && role !== 'AXSheet') popUp = r.kids(el).find(isPopUp);
		const location = popUp ? r.str(popUp, 'AXValue') : null;
		return 'シート=' + sheet + ' 場所=' + (location ?? (r.isCut() ? '読めず' : '不明'));
	};
	const brief = (r, el) => {
		if (!el) return r.isCut() ? '読めず' : 'none';
		const role = r.str(el, 'AXRole');
		const subrole = r.str(el, 'AXSubrole');
		const name = r.str(el, 'AXTitle') || r.str(el, 'AXDescription') || '';
		const value = r.str(el, 'AXValue');
		const enabled = r.bool(el, 'AXEnabled');
		if (r.isCut()) return '読めず';
		return role + (subrole ? '/' + subrole : '') + '[' + name + ']' + (value === null ? '' : '=' + value) + (enabled === false ? '(disabled)' : '');
	};
	// 窓の状態を1行にする。途中で打ち切っても残るよう、シートと場所を先に読む。ファイルの一覧は長いので読まない
	const panelState = (limit) => {
		const r = reader(limit);
		const parts = [];
		const walk = (el, depth) => {
			for (const kid of r.kids(el)) {
				if (r.isCut()) return;
				const role = r.str(kid, 'AXRole');
				if (['AXSheet', 'AXTextField', 'AXComboBox', 'AXButton'].includes(role)) parts.push(brief(r, kid));
				if (depth < 6 && !['AXBrowser', 'AXOutline', 'AXTable', 'AXList', 'AXScrollArea'].includes(role)) walk(kid, depth + 1);
			}
		};
		try {
			const panel = dialog();
			parts.push(panel ? place(r, panel) : '窓なし');
			// キーを受けるのはシステム全体のフォーカスの先。WebLAV の中のフォーカスとずれることがあるので両方残す
			const system = $.AXUIElementCreateSystemWide();
			parts.push('front=' + frontPid());
			parts.push('systemFocus=' + brief(r, r.get(system, 'AXFocusedApplication')) + '>' + brief(r, r.get(system, 'AXFocusedUIElement')));
			parts.push('appFocus=' + brief(r, r.get(app, 'AXFocusedWindow')) + '>' + brief(r, r.get(app, 'AXFocusedUIElement')));
			if (panel) walk(panel, 0);
		} catch (error) {
			parts.push('読めない: ' + error);
		}
		return '[' + since(r.started) + '] ' + parts.join(', ') + (r.isCut() ? ' (途中まで)' : '') + ' (読むのに ' + (Date.now() - r.started) + 'ms)';
	};
	// seconds だけ待ち、その終わりの0.2秒で状態を読む
	const waitWithState = (seconds) => {
		const until = Date.now() + seconds * 1000;
		delay(Math.max(0, seconds - 0.2));
		const state = panelState(200);
		delay(Math.max(0, (until - Date.now()) / 1000));
		return state;
	};
	// 窓が閉じるのを待ち、その間にシートと場所が替わった時刻を残す。キーを打ち終えた後なので、読んでもキーは遅れない。
	// 変化は、前に読めた回の読み始め (なければ「選ぶ前」の読み始め) と、その行を読み終えた時刻の間に起きている。窓がキーを処理している間は
	// 読み取りが待たされ、読み始めが Return の直後でも、処理が終わった後の状態が返ることがある。待たされても読めるよう、上限は長くする
	const waitClosed = () => {
		const changes = [];
		let last = null;
		let readBefore = null;
		const waitStarted = Date.now();
		for (let i = 0; i < 50 && Date.now() - waitStarted < 10000; i++) {
			const r = reader(2000);
			const panel = dialog();
			if (!panel) break;
			let now;
			let complete = false;
			try {
				now = place(r, panel);
				complete = !r.isCut();
			} catch (error) {
				// 閉じる途中の要素は読めないことがある。閉じたかは dialog() で見る
				now = '読めず (' + error + ')';
			}
			if (now !== last) changes.push('[' + since(r.started) + (readBefore === null ? '' : '。前に読めたのは ' + (r.started - readBefore) + 'ms 前') + '] ' + now + ' (読むのに ' + (Date.now() - r.started) + 'ms)');
			last = now;
			if (complete) readBefore = r.started;
			delay(0.1);
		}
		return changes;
	};
`;

/**
 * 出ているフォルダー選択の窓で、場所を打って選ぶ (「フォルダへ移動」の Cmd+Shift+G)。
 * 窓の中身は別のプロセス (openAndSavePanelService) が描く。利用者と同じ経路になるよう、キーで操作する。
 * キーがほかのアプリへ入らないよう、打つたびに WebLAV が前面かを確かめ、外れていたら打たずに落とす
 */
export function chooseInDialog(pid, folder) {
	return jxa(
		`${AX}${PANEL_STATE}
	const se = Application('System Events');
	if (!dialog()) throw new Error('フォルダー選択の窓が無い');
	bringDialogFront();
	const guard = (step) => { if (!isFront()) throw new Error(step + ': WebLAV が前面でないので打たない'); };
	if (!dialogReady()) throw new Error('フォルダー選択の窓が前面にならないので打たない (' + focusState() + ')');
	// 日本語の入力ソースのままだと、打った場所が変換に入って移れない。打つ間だけ英字にして、落ちても戻す
	ObjC.import('Carbon');
	let beforeNavigate;
	let beforeChoose;
	const inputSource = $.TISCopyCurrentKeyboardInputSource();
	try {
		$.TISSelectInputSource($.TISCopyCurrentASCIICapableKeyboardInputSource());
		delay(0.3);
${GO_TO_PATH}
		// 打つ途中で前面が替わっても残りがほかのアプリへ入らないよう、区切って打ち、そのつど確かめる
		// 日本語などはキーで打てないので、貼り付ける
		if (/[^ -~]/.test(args.folder)) {
			const sa = Application.currentApplication();
			sa.includeStandardAdditions = true;
			sa.setTheClipboardTo(args.folder);
			guard('場所を貼る前');
			se.keystroke('a', { using: 'command down' });
			se.keystroke('v', { using: 'command down' });
		} else for (let i = 0; i < args.folder.length; i += 8) {
			guard('場所を打つ前');
			se.keystroke(args.folder.slice(i, i + 8));
		}
		beforeNavigate = waitWithState(0.5);
		guard('移動する前');
		sent.navigate = Date.now();
		se.keyCode(36);
		took.navigate = Date.now() - sent.navigate;
		beforeChoose = waitWithState(1);
		guard('選ぶ前');
		sent.choose = Date.now();
		se.keyCode(36);
		took.choose = Date.now() - sent.choose;
	} finally {
		$.TISSelectInputSource(inputSource);
	}
	const changes = waitClosed();
	if (dialog()) throw new Error(['窓が閉じない', '移動する前: ' + beforeNavigate, '選ぶ前: ' + beforeChoose, '選んだ後の変化: ' + changes.join(' → '), '待った後: ' + panelState(1000), 'Return を打つのにかかった時間: 移動 ' + took.navigate + 'ms、選ぶ ' + took.choose + 'ms'].join('\\n'));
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
		{ appName },
		// 一覧が出るのを待つ間に部品を何度も読むので、混んだ VM では長くかかる
		{ timeout: 120_000 }
	);
}

/** ごみ箱の中の名前。フルディスクアクセスの許可で読む */
export function trashNames() {
	return fs.readdir(path.join(os.homedir(), '.Trash'));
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

async function listeningPid(port) {
	try {
		const { stdout } = await execFileAsync('lsof', ['-nP', `-iTCP:${port}`, '-sTCP:LISTEN', '-t']);
		return Number(stdout.trim().split('\n')[0]) || null;
	} catch {
		return null;
	}
}

export function readLog() {
	return readLogs(path.join(HOME, 'logs'));
}

/** ログのうち、`texts` を全部含む行 */
export const logLines = async (...texts) =>
	(await readLog()).split('\n').filter((line) => texts.every((text) => line.includes(text)));

/** ログのうち、`texts` を全部含む行の数 */
export const logCount = async (...texts) => (await logLines(...texts)).length;

/** 確かめ用の WebLAV の DB に SQL を流す */
export const runSql = (statement) => runSqlOn(DATABASE, statement);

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
		return callWithLimit('open', [
			'-n',
			...(activate ? [] : ['-g']),
			...Object.entries(env).flatMap(([key, value]) => ['--env', `${key}=${value}`]),
			// 落ちたときのパニックや例外の文言は標準エラーにしか出ないので、指定があれば残す
			...(process.env.WEBLAV_E2E_STDERR ? ['--stderr', process.env.WEBLAV_E2E_STDERR] : []),
			APP
		]);
	const { error } = await jxa(
		`ObjC.import('AppKit');
${OPEN_WITH}
		const code = (s) => [...s].reduce((n, c) => n * 256 + c.charCodeAt(0), 0);
		const event = $.NSAppleEventDescriptor.appleEventWithEventClassEventIDTargetDescriptorReturnIDTransactionID(
			code('aevt'), code('oapp'), $.NSAppleEventDescriptor.nullDescriptor, -1, 0);
		event.setParamDescriptorForKeyword($.NSAppleEventDescriptor.descriptorWithEnumCode(code(args.reason)), code('prdt'));
		const config = $.NSWorkspaceOpenConfiguration.configuration;
		config.appleEvent = event;
		config.activates = args.activate;
		config.createsNewApplicationInstance = true;
		config.environment = $(args.env);
		return openWith(config)`,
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
	openWindowOnLaunch = false,
	reason,
	firstRun = false,
	preserveConfig = false
} = {}) {
	// 前に落ちた回のものが残っていれば、同じデータの置き場を使うので先に止める
	await stopLeftover();
	if (fresh) await fs.rm(HOME, { recursive: true, force: true });
	await fs.mkdir(HOME, { recursive: true });
	const configExists = await fileExists(path.join(HOME, 'config.toml'));
	// ADR: 起動し直し (fresh: false) は、前の起動とテストが書き換えた設定 (メニューで選んだ言語など) をそのまま使う。
	// 設定を変える引数を一緒に渡したら、黙って捨てずに断る
	if (preserveConfig && (port !== PORT || trayLanguage || openWindowOnLaunch))
		throw new Error(
			'起動し直し (fresh: false) では、設定を変える引数 (port・trayLanguage・openWindowOnLaunch) を渡さない'
		);
	if (!firstRun && !(preserveConfig && configExists))
		await writeTestConfig(HOME, port, openWindowOnLaunch, trayLanguage);
	await fs.rm(path.join(HOME, 'weblav.addr'), { force: true });
	await openApp({ reason, activate: firstRun });
	try {
		return await waitReady();
	} catch (error) {
		// 止めるとポートの状態が消えるので、記録 (`captureEvidence`) の分を先に取る
		error.network = await networkState();
		await stopLeftover();
		throw error;
	}
}

/**
 * 速さの絞り (macos-vm/prepare.sh) と WebLAV のポートの状態。絞りがポートを通さず、API が応えないことがまれにあるので、
 * 失敗の記録に残す。取れなければ、その理由を返す
 */
async function networkState() {
	try {
		const { stdout } = await execFileAsync(
			'/bin/bash',
			[
				'-c',
				`echo admin | sudo -S -p '' bash -c 'dnctl show; pfctl -s info; pfctl -s dummynet -v; netstat -anv -p tcp | grep 18370' 2>&1 || true`
			],
			{ timeout: 15_000 }
		);
		return stdout;
	} catch (error) {
		return String(error.stack || error);
	}
}

async function waitReady() {
	const actualPort = await waitAddr(() => readAddrFile(HOME));
	const pid = await waitFor(() => listeningPid(actualPort), Boolean, {
		label: '待ち受けているプロセス'
	});
	const api = await waitApi(actualPort, { database: DATABASE });
	api.username = ADMIN_USERNAME;
	// メニューバーのアイコンが出るまで (イベントループが回り始めるまで)
	await waitFor(
		() => menuBarIconCount(pid).catch(() => 0),
		(n) => n > 0,
		{ label: 'メニューバーのアイコンが出る' }
	);
	return { pid, port: actualPort, api };
}

/**
 * `press` で再起動を選び、起動し直した WebLAV が、同じデータの置き場で応答するまで待つ。
 *
 * サンドボックスの中の WebLAV が起動したアプリには、環境変数が渡らない。確かめ用の置き場で動くよう、
 * 起動し直す間だけ launchd に持たせる (ほかのアプリにも渡るので、必ず消す)。
 */
export async function restartWith(running, press) {
	const env = Object.entries(appEnv());
	try {
		for (const [name, value] of env) await execFileAsync('launchctl', ['setenv', name, value]);
		await press();
		await waitExit(running.pid, { label: '前のプロセスが終わる', timeout: 30_000 });
		return await waitReady();
	} finally {
		await Promise.all(env.map(([name]) => execFileAsync('launchctl', ['unsetenv', name])));
	}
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

/**
 * 動いている WebLAV を、Finder・Spotlight・Launchpad から開き直すのと同じく開く (動いているアプリに `rapp` が届く)。
 * 同じ束の WebLAV がほかに動いていると、どちらに届くか決まらないので、確かめ用のものだけが動いているときに使う。
 * 返すのは、開いたプロセスの番号
 */
export async function reopenApp() {
	const { error, pid } = await jxa(
		`ObjC.import('AppKit');
${OPEN_WITH}
		const config = $.NSWorkspaceOpenConfiguration.configuration;
		config.activates = true;
		return openWith(config)`,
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
	const gone = await stoppableWeblav(running.pid);
	if (!gone) return;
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
	await killAndWait(running.pid, gone);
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
	// 窓の操作で落ちてアプリを止めると、この要求も落ちる。先に起きた失敗のほうを伝える
	picked.catch(() => {});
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
		{ url },
		// 名前とパスワードを尋ねる窓が出ると、答えるまで返らない
		{ timeout: 60_000 }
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

/**
 * ログインした画面のセッション (launchd の Aqua) で動いているかを確かめる。Herdr のサーバーのように launchd から
 * 直に立った処理の下 (Background) では、アクセシビリティの許可が効かず、前面のアプリも読めない
 */
export async function assertGuiSession() {
	const { stdout } = await execFileAsync('launchctl', ['managername']);
	if (stdout.trim() !== 'Aqua')
		throw new Error(
			`ログインした画面のセッションで動いていません (${stdout.trim()})。just macos-check-vm で流してください`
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
${WINDOW_LIST}
		const front = $.NSWorkspace.sharedWorkspace.frontmostApplication;
		const screens = $.NSScreen.screens;
		const displays = [];
		for (let i = 0; i < screens.count; i++) {
			const screen = screens.objectAtIndex(i);
			const f = screen.frame;
			displays.push({ frame: { x: f.origin.x, y: f.origin.y, width: f.size.width, height: f.size.height }, scale: screen.backingScaleFactor });
		}
		return {
			frontmost: front.isNil() ? null : { name: ObjC.unwrap(front.localizedName), pid: front.processIdentifier },
			displays,
			windows: windowList().map((w) => ({ owner: w.kCGWindowOwnerName ?? null, pid: w.kCGWindowOwnerPID, name: w.kCGWindowName ?? null, layer: w.kCGWindowLayer, bounds: w.kCGWindowBounds, onScreen: w.kCGWindowIsOnscreen ?? true }))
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
				'Saved Application State'
			]) {
				await fs.rm(path.join(CONTAINER, 'Library', name), { recursive: true, force: true });
			}
		}
		return launch({ ...options, preserveConfig: options.fresh === false });
	},
	stop: quit,
	stopLeftover,
	async captureEvidence(dir, ctx) {
		const { errors, attempt, json, copyIfExists, writeCommon, report } = evidenceWriter(dir);
		// 画面が止まっていると、画面を読む所で確認の全体が終わるので、落ちた理由を先に残す
		await writeCommon(ctx);
		await attempt('app-logs', () => copyIfExists(path.join(HOME, 'logs'), 'app-logs'));
		await attempt('network.txt', async () =>
			fs.writeFile(path.join(dir, 'network.txt'), ctx.error?.network ?? (await networkState()))
		);
		const state = await attempt('windows', desktopState);
		await attempt('windows.json', () => json('windows.json', state ?? { error: errors.at(-1) }));
		const screenErrors = [];
		for (let i = 0; i < (state?.displays.length ?? ctx.startState?.displays.length ?? 0); i++) {
			try {
				// 材料を取る間に止まると、後片付けまで止まるので、待つ長さを区切る
				await callWithLimit(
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
		report();
	}
};

/** 必要な許可を確かめる。フルディスクアクセスはコンテナとネットワークボリュームの読み書きに要る */
export async function assertPermissions() {
	const accessibility = await jxa(
		`ObjC.import('ApplicationServices'); return $.AXIsProcessTrusted();`
	);
	// 利用者の TCC.db は、入れ直した Mac では許可を記録するまで無い。無ければ、システムの TCC.db で見る
	// (フルディスクアクセスが無いと EPERM になるのを macOS 27.3 で確かめた)。どちらも無ければ判定できないので落とす
	let fullDiskAccess;
	for (const db of [
		path.join(os.homedir(), 'Library/Application Support/com.apple.TCC/TCC.db'),
		'/Library/Application Support/com.apple.TCC/TCC.db'
	]) {
		try {
			const handle = await fs.open(db, 'r');
			await handle.close();
			fullDiskAccess = true;
			break;
		} catch (error) {
			if (error.code === 'ENOENT') continue;
			if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
			fullDiskAccess = false;
			break;
		}
	}
	if (fullDiskAccess === undefined)
		throw new Error('TCC.db が見つからないので、フルディスクアクセスの許可を判定できない');
	const missing = [
		...(accessibility ? [] : ['「アクセシビリティ」']),
		...(fullDiskAccess ? [] : ['「フルディスクアクセス」'])
	];
	await callWithLimit('open', ['-g', '-j', '-b', 'com.apple.systemevents']).catch(() => {});
	const automationPermission = () =>
		jxa(`
	ObjC.import('CoreServices');
	ObjC.bindFunction('AEDeterminePermissionToAutomateTarget', ['int', ['void *', 'unsigned int', 'unsigned int', 'bool']]);
	const desc = $.NSAppleEventDescriptor.descriptorWithBundleIdentifier('com.apple.systemevents').aeDesc;
	return $.AEDeterminePermissionToAutomateTarget(desc, 0x2a2a2a2a, 0x2a2a2a2a, false);
`);
	// -600 は、System Events がまだ起動していない
	const automation = await waitFor(automationPermission, (code) => code !== -600, {
		label: 'System Events が起動する'
	});
	if (![0, -1744, -1743].includes(automation))
		throw new Error(
			`System Events のオートメーションの許可を確認できません (コード: ${automation})`
		);
	if (automation !== 0) missing.push('「オートメーション」の「System Events」');
	if (missing.length > 0)
		throw new Error(
			`VM のゲストエージェントに許可がありません: ${missing.join('、')}。vm-checks の README「macOS の流し手」のとおりに与えてください`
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
${WINDOW_LIST}
	return windowList().filter((w) => args.owners.includes(w.kCGWindowOwnerName)).map((w) => ({ owner: w.kCGWindowOwnerName, name: w.kCGWindowName || '', layer: w.kCGWindowLayer }));
`,
				{ owners: SYSTEM_DIALOG_OWNERS },
				// 止まった読みを待ち続けると、テストの後で見張りを止められず、確認の全体が終わらない。
				// 画面が止まっていないかは、テストの側の呼び出しが確かめる
				{ timeout: 10_000, run: execFileAsync }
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
