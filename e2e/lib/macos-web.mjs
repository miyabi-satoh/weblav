// macOS のアプリのウィンドウ (WKWebView) の中のページを、アクセシビリティから読んで押す。
// WKWebView はページの中身を、アプリに AXEnhancedUserInterface を立てるまでアクセシビリティに出さない
// (VoiceOver が立てるのと同じ)。読む前に毎回立てる。
import { jxa, waitFor } from './macos.mjs';

// ページの要素の読み書き。`find(q)` は前面のウィンドウ (無ければ最初のウィンドウ) の中から、
// 役割 (`q.role`・`q.subrole`) と名前 (`q.name`: 題・説明・値のどれかと一致、`q.contains` なら含む。`q.pattern` は正規表現) で探す
const WEB = `
	ObjC.import('AppKit');
	ObjC.import('ApplicationServices');
	ObjC.import('CoreGraphics');
	const get = (el, n) => { const r = Ref(); return el && $.AXUIElementCopyAttributeValue(el, $(n), r) === 0 ? ObjC.castRefToObject(r[0]) : null; };
	const str = (el, n) => { const v = get(el, n); try { return v && v.isKindOfClass($.NSString) ? v.js : null; } catch { return null; } };
	const kids = (el) => { const v = get(el, 'AXChildren'); const o = []; for (let i = 0; v && i < v.count; i++) o.push(v.objectAtIndex(i)); return o; };
	const app = $.AXUIElementCreateApplication(args.pid);
	$.AXUIElementSetAttributeValue(app, $('AXEnhancedUserInterface'), $.kCFBooleanTrue);
	const windows = () => { const v = get(app, 'AXWindows'); const o = []; for (let i = 0; v && i < v.count; i++) o.push(v.objectAtIndex(i)); return o; };
	const front = () => get(app, 'AXFocusedWindow') ?? windows()[0] ?? null;
	const names = (el) => [str(el, 'AXTitle'), str(el, 'AXDescription'), str(el, 'AXValue')].filter(Boolean);
	const matches = (el, q) => (!q.role || str(el, 'AXRole') === q.role) && (!q.subrole || str(el, 'AXSubrole') === q.subrole) && (!q.pattern || names(el).some((n) => new RegExp(q.pattern).test(n))) && (!q.name || names(el).some((n) => q.contains ? n.includes(q.name) : n === q.name));
	const find = (q, root = front()) => {
		const stack = root ? [root] : [];
		let seen = 0;
		while (stack.length > 0 && seen < 5000) {
			const el = stack.shift();
			seen++;
			if (matches(el, q)) return el;
			stack.push(...kids(el));
		}
		return null;
	};
	const describe = (root = front(), depth = 0, out = []) => {
		if (!root || depth > 40 || out.length > 600) return out;
		const role = str(root, 'AXRole');
		const label = names(root).join(' | ').slice(0, 80);
		if (role !== 'AXGroup' || label) out.push('  '.repeat(Math.min(depth, 14)) + role + (label ? ' ' + label : ''));
		for (const k of kids(root)) describe(k, depth + 1, out);
		return out;
	};
`;

/** ウィンドウの題と種類 (`AXStandardWindow`・`AXDialog` など) と、シートが出ているか */
export function appWindows(pid) {
	return jxa(
		`${WEB}
	return windows().map((w) => ({ title: str(w, 'AXTitle') ?? '', subrole: str(w, 'AXSubrole') ?? '', sheet: kids(w).some((k) => str(k, 'AXRole') === 'AXSheet') }));`,
		{ pid }
	);
}

/** 前面のウィンドウの中身を、字下げした行で返す (落ちたときの手がかり) */
export function describeWindow(pid) {
	return jxa(`${WEB} return describe();`, { pid });
}

/** 前面のウィンドウに、`query` に合う要素があるか */
export function hasElement(pid, query) {
	return jxa(`${WEB} return find(args.query) !== null;`, { pid, query });
}

/** `query` に合う要素が出るまで待つ。出なければ、ウィンドウの中身を添えて落とす */
export async function waitElement(pid, query, { label, timeout = 15_000 } = {}) {
	try {
		await waitFor(
			() => hasElement(pid, query),
			Boolean,
			{ label: label ?? JSON.stringify(query), timeout }
		);
	} catch (error) {
		const tree = await describeWindow(pid).catch(() => []);
		throw new Error(`${error.message}\n--- 前面のウィンドウ ---\n${tree.join('\n')}`);
	}
}

/** `query` に合う要素を押す (AXPress。VoiceOver で押すのと同じ) */
export async function press(pid, query, options = {}) {
	await waitElement(pid, query, options);
	return jxa(
		`${WEB}
	const el = find(args.query);
	if (!el) throw new Error('要素が無い: ' + JSON.stringify(args.query));
	if ($.AXUIElementPerformAction(el, $('AXPress')) !== 0) throw new Error('押せない: ' + JSON.stringify(args.query));`,
		{ pid, query }
	);
}

/**
 * `query` に合う要素の真ん中を、マウスで押す。`command` なら ⌘ を押しながら、`button` ('left'・'right'・'middle') のボタンで押す。
 * 合成のクリックは WebLAV が前面でないとほかのアプリに入るので、前面かを確かめてから押す
 */
export async function click(pid, query, { command = false, button = 'left', ...options } = {}) {
	await waitElement(pid, query, options);
	return jxa(
		`${WEB}
	const el = find(args.query);
	if (!el) throw new Error('要素が無い: ' + JSON.stringify(args.query));
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	for (let i = 0; i < 30 && $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier !== args.pid; i++) delay(0.1);
	if ($.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier !== args.pid) throw new Error('WebLAV が前面でないので押さない');
	// FIX: JXA から AXValueGetValue を呼ぶと osascript が落ちる。AXValue の説明の文字列 ({value = x:10 y:20 ...}) から読む
	const value = (name, a, b) => {
		const text = get(el, name).description.js;
		const match = text.match(new RegExp(a + ':(-?[0-9.]+) ' + b + ':(-?[0-9.]+)'));
		if (!match) throw new Error(name + ' を読めない: ' + text);
		return [Number(match[1]), Number(match[2])];
	};
	const [x, y] = value('AXPosition', 'x', 'y');
	const [w, h] = value('AXSize', 'w', 'h');
	const point = $.CGPointMake(x + w / 2, y + h / 2);
	const kind = { left: ['LeftMouseDown', 'LeftMouseUp', 'Left'], right: ['RightMouseDown', 'RightMouseUp', 'Right'], middle: ['OtherMouseDown', 'OtherMouseUp', 'Center'] }[args.button];
	const down = $['kCGEvent' + kind[0]];
	const up = $['kCGEvent' + kind[1]];
	const mouseButton = $['kCGMouseButton' + kind[2]];
	const flags = args.command ? $.kCGEventFlagMaskCommand : 0;
	for (const type of [down, up]) {
		const event = $.CGEventCreateMouseEvent(null, type, point, mouseButton);
		$.CGEventSetFlags(event, flags);
		$.CGEventPost($.kCGHIDEventTap, event);
		delay(0.1);
	}`,
		{ pid, query, command, button }
	);
}

/** アプリのメニュー (メニューバー) の `menu` の `title` の項目を押す */
export function pressAppMenuItem(pid, menu, title) {
	return jxa(
		`const process = Application('System Events').processes.whose({ unixId: args.pid })[0];
	process.menuBars[0].menuBarItems.byName(args.menu).menus[0].menuItems.byName(args.title).click();`,
		{ pid, menu, title }
	);
}

/** 保存・ファイル選択の窓 (シートか、独立した窓) が出ているか */
export async function panelShown(pid) {
	const windows = await appWindows(pid);
	return windows.some((w) => w.sheet || w.subrole === 'AXDialog');
}

/**
 * 出ている保存・ファイル選択の窓で、「場所へ移動」(⌘⇧G) に `location` を打って Return で移り、もう一度 Return で決める。
 * 窓の中身は別のプロセスが描くので、キーで操作する。打つたびに WebLAV が前面かを確かめ、外れていたら打たずに落とす。
 * 打つ間だけ英字の入力ソースにする (日本語のままだと変換に入るため)
 */
export async function choosePath(pid, location) {
	await waitFor(() => panelShown(pid), Boolean, { label: '保存・ファイル選択の窓が出る' });
	await jxa(
		`ObjC.import('AppKit');
	ObjC.import('Carbon');
	const se = Application('System Events');
	const front = () => $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier === args.pid;
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	for (let i = 0; i < 30 && !front(); i++) delay(0.1);
	delay(0.5);
	const guard = (step) => { if (!front()) throw new Error(step + ': WebLAV が前面でないので打たない'); };
	const inputSource = $.TISCopyCurrentKeyboardInputSource();
	try {
		$.TISSelectInputSource($.TISCopyCurrentASCIICapableKeyboardInputSource());
		delay(0.3);
		guard('始める前');
		se.keystroke('g', { using: ['command down', 'shift down'] });
		delay(1);
		for (let i = 0; i < args.location.length; i += 8) {
			guard('場所を打つ前');
			se.keystroke(args.location.slice(i, i + 8));
		}
		delay(0.5);
		guard('移動する前');
		se.keyCode(36);
		delay(1.5);
		guard('決める前');
		se.keyCode(36);
	} finally {
		$.TISSelectInputSource(inputSource);
	}`,
		{ pid, location }
	);
	await waitFor(() => panelShown(pid).then((shown) => !shown), Boolean, {
		label: '保存・ファイル選択の窓が閉じる'
	});
}

/**
 * `query` に合う入力欄にフォーカスを移し、`text` を打つ (英字の入力ソースで)。打つたびに WebLAV が前面かを確かめる。
 * 値を直に書き換えず打つのは、ページの入力のイベント (保存していない変更の判定など) を通すため
 */
export async function typeInto(pid, query, text, { replace = false } = {}) {
	await click(pid, query);
	await jxa(
		`${WEB}
	ObjC.import('Carbon');
	const el = find(args.query);
	if (!el) throw new Error('要素が無い: ' + JSON.stringify(args.query));
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	const mine = () => $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier === args.pid;
	for (let i = 0; i < 30 && !mine(); i++) delay(0.1);
	$.AXUIElementSetAttributeValue(el, $('AXFocused'), $.kCFBooleanTrue);
	delay(0.3);
	const inputSource = $.TISCopyCurrentKeyboardInputSource();
	const ascii = $.TISCopyCurrentASCIICapableKeyboardInputSource();
	// 欄にフォーカスが移った後、WebKit が少し遅れて入力ソースを戻すことがある。英字のままかを1文字ごとに確かめる
	const sourceId = (source) => ObjC.castRefToObject($.TISGetInputSourceProperty(source, $.kTISPropertyInputSourceID)).js;
	const asciiId = sourceId(ascii);
	const asciiNow = () => sourceId($.TISCopyCurrentKeyboardInputSource()) === asciiId;
	const ensureAscii = () => {
		for (let i = 0; i < 20 && !asciiNow(); i++) { $.TISSelectInputSource(ascii); delay(0.1); }
		if (!asciiNow()) throw new Error('英字の入力ソースに切り替わらない');
	};
	try {
		delay(0.5);
		ensureAscii();
		delay(0.3);
		if (!mine()) throw new Error('WebLAV が前面でないので打たない');
		if (args.replace) Application('System Events').keystroke('a', { using: 'command down' });
		for (const ch of args.text) {
			ensureAscii();
			if (!mine()) throw new Error('WebLAV が前面でないので打たない');
			Application('System Events').keystroke(ch);
		}
	} finally {
		$.TISSelectInputSource(inputSource);
	}`,
		{ pid, query, text, replace }
	);
}

/** Return か Esc を WebLAV に送る (確認の窓の既定のボタンか、取り消し)。WebLAV が前面でなければ送らない */
export function pressKey(pid, key) {
	return jxa(
		`ObjC.import('AppKit');
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	for (let i = 0; i < 30 && $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier !== args.pid; i++) delay(0.1);
	delay(0.3);
	if ($.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier !== args.pid) throw new Error('WebLAV が前面でないので打たない');
	Application('System Events').keyCode(args.key === 'return' ? 36 : 53);`,
		{ pid, key }
	);
}

/** アプリが出しているメニュー (右クリックのメニューなど。メニューバーは除く) の項目を読む */
export function describeMenus(pid) {
	return jxa(
		`${WEB}
	const out = [];
	const walk = (el, depth) => { if (depth > 6) return; const role = str(el, 'AXRole'); if (role === 'AXMenu' || role === 'AXMenuItem') out.push('  '.repeat(depth) + role + ' ' + names(el).join(' | ')); for (const k of kids(el)) walk(k, depth + 1); };
	const stack = [app];
	for (let seen = 0; stack.length > 0 && seen < 8000; seen++) {
		const el = stack.shift();
		const role = str(el, 'AXRole');
		if (role === 'AXMenu') walk(el, 0);
		else if (role !== 'AXMenuBar') stack.push(...kids(el));
	}
	return out;`,
		{ pid }
	);
}

/** 出ているメニュー (右クリックのメニューなど) の `title` の項目を押す */
export async function pressMenu(pid, title) {
	await waitFor(() => describeMenus(pid), (lines) => lines.some((line) => line.endsWith(`AXMenuItem ${title}`)), {
		label: `メニューに「${title}」が出る`
	});
	return jxa(
		`${WEB}
	const stack = [app];
	for (let seen = 0; stack.length > 0 && seen < 8000; seen++) {
		const el = stack.shift();
		const role = str(el, 'AXRole');
		if (role === 'AXMenuItem' && names(el).includes(args.title)) {
			$.AXUIElementPerformAction(el, $('AXPress'));
			return true;
		}
		if (role !== 'AXMenuBar') stack.push(...kids(el));
	}
	throw new Error('メニューに項目が無い: ' + args.title);`,
		{ pid, title }
	);
}
