// macOS のアプリのウィンドウ (WKWebView) の中のページを、アクセシビリティから読んで押す。
// WKWebView はページの中身を、アプリに AXEnhancedUserInterface を立てるまでアクセシビリティに出さない
// (VoiceOver が立てるのと同じ)。読む前に毎回立てる。
import { jxa, waitFor } from './macos.mjs';
import { callWithLimit } from './macos-call.mjs';
import { AX_IMPORTS, axGet, FRONT_PID, GO_TO_PATH, MAIN_MENU_PROCESS } from './macos-jxa.mjs';

// ページの要素の読み書き。`find(q)` は前面のウィンドウ (無ければ最初のウィンドウ) の中から、
// 役割 (`q.role`・`q.subrole`) と名前 (`q.name`: 題・説明・値のどれかと一致、`q.contains` なら含む。`q.pattern` は正規表現) で探す
const WEB = `
${AX_IMPORTS}
	ObjC.import('CoreGraphics');
${axGet('get')}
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

/** 前面のウィンドウで `query` に合う要素の数 */
export function countElements(pid, query) {
	return jxa(
		`${WEB}
	const stack = front() ? [front()] : [];
	let count = 0;
	while (stack.length) {
		const el = stack.shift();
		if (matches(el, args.query)) count++;
		stack.push(...kids(el));
	}
	return count;`,
		{ pid, query }
	);
}

/** `query` に合う要素が出るまで待つ。出なければ、ウィンドウの中身を添えて落とす */
export async function waitElement(pid, query, { label, timeout = 15_000 } = {}) {
	try {
		await waitFor(() => hasElement(pid, query), Boolean, {
			label: label ?? JSON.stringify(query),
			timeout
		});
	} catch (error) {
		const tree = await describeWindow(pid).catch(() => []);
		throw new Error(`${error.message}\n--- 前面のウィンドウ ---\n${tree.join('\n')}`);
	}
}

/**
 * キーを受ける要素が、`query` に合う要素の中に入るまで待つ。ウィンドウや吹き出しは、出てからキーを受けるまでに
 * 少しかかり、その間に送ったキーは届かない
 */
export async function waitFocusWithin(pid, query) {
	return waitFor(
		() =>
			jxa(
				`${WEB}
	const chain = [];
	let within = false;
	for (let el = get(app, 'AXFocusedUIElement'); el && chain.length < 40; el = get(el, 'AXParent')) {
		if (chain.length > 0 && matches(el, args.query)) within = true;
		chain.push([str(el, 'AXRole'), ...names(el)].join(' ').slice(0, 80));
	}
	return { within, chain };`,
				{ pid, query }
			),
		(focus) => focus.within,
		{ label: `フォーカスが ${JSON.stringify(query)} の中に入る` }
	);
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
	for (let i = 0; i < 30 && ${FRONT_PID} !== args.pid; i++) delay(0.1);
	if (${FRONT_PID} !== args.pid) throw new Error('WebLAV が前面でないので押さない');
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
		`${MAIN_MENU_PROCESS}
	process.menuBars[0].menuBarItems.byName(args.menu).menus[0].menuItems.byName(args.title).click();`,
		{ pid, menu, title }
	);
}

/** ウィンドウに出ているシートの中の画像 (AXImage) の数。シートが無ければ null */
export function sheetImageCount(pid) {
	return jxa(
		`${WEB}
	// 前面のウィンドウのシートを先に見る (ほかのウィンドウに別のシートが残っていても取り違えない)
	const sheet = [front(), ...windows()].filter(Boolean).flatMap((w) => [w, ...kids(w)]).find((el) => str(el, 'AXRole') === 'AXSheet');
	if (!sheet) return null;
	let count = 0;
	const stack = [sheet];
	while (stack.length > 0) {
		const el = stack.shift();
		if (str(el, 'AXRole') === 'AXImage') count++;
		stack.push(...kids(el));
	}
	return count;`,
		{ pid }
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
	const front = () => ${FRONT_PID} === args.pid;
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	for (let i = 0; i < 30 && !front(); i++) delay(0.1);
	delay(0.5);
	const guard = (step) => { if (!front()) throw new Error(step + ': WebLAV が前面でないので打たない'); };
	const inputSource = $.TISCopyCurrentKeyboardInputSource();
	try {
		$.TISSelectInputSource($.TISCopyCurrentASCIICapableKeyboardInputSource());
		delay(0.3);
${GO_TO_PATH}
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
 * `query` に合う入力欄にフォーカスを移し、`text` を貼り付けて入れる。貼る前に WebLAV が前面かを確かめる。
 * 値を直に書き換えず貼り付けるのは、ページの入力のイベント (保存していない変更の判定など) を通すため
 */
export async function typeInto(pid, query, text, { replace = false } = {}) {
	await click(pid, query);
	await jxa(
		`${WEB}
	const el = find(args.query);
	if (!el) throw new Error('要素が無い: ' + JSON.stringify(args.query));
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	const mine = () => ${FRONT_PID} === args.pid;
	for (let i = 0; i < 30 && !mine(); i++) delay(0.1);
	$.AXUIElementSetAttributeValue(el, $('AXFocused'), $.kCFBooleanTrue);
	delay(0.3);
	// 打たずに貼り付ける。1文字ずつ打つと、打った直後に日本語入力がかなに切り替わり、変換に入ることがある (英字かを確かめても防げない)。
	// クリップボードの文字は元に戻す (文字以外の中身は戻らない)
	const pasteboard = $.NSPasteboard.generalPasteboard;
	const saved = pasteboard.stringForType($.NSPasteboardTypeString);
	const before = str(el, 'AXValue');
	try {
		delay(0.3);
		if (!mine()) throw new Error('WebLAV が前面でないので打たない');
		pasteboard.clearContents;
		pasteboard.setStringForType($(args.text), $.NSPasteboardTypeString);
		if (args.replace) {
			// 先に空にする。同じ文字が元から入っていると、貼り付けが済んだかを値で見分けられないため
			Application('System Events').keystroke('a', { using: 'command down' });
			Application('System Events').keyCode(51);
			for (let i = 0; i < 20 && str(el, 'AXValue'); i++) delay(0.1);
			if (str(el, 'AXValue')) throw new Error('欄を空にできない');
		}
		if (!mine()) throw new Error('WebLAV が前面でないので打たない');
		Application('System Events').keystroke('v', { using: 'command down' });
		// ページが貼り付けを読む前にクリップボードを戻さないよう、欄に入ったのを見てから戻す
		// 置き換えなら、空にした欄が狙った文字そのものになったかで見る
		const pasted = () => { const v = str(el, 'AXValue'); return v !== null && (args.replace ? v === args.text : v !== before && v.includes(args.text)); };
		for (let i = 0; i < 50 && !pasted(); i++) delay(0.1);
		if (!pasted()) throw new Error('貼り付けた文字が欄に入らない: ' + args.text);
	} finally {
		pasteboard.clearContents;
		if (!saved.isNil()) pasteboard.setStringForType(saved, $.NSPasteboardTypeString);
	}`,
		{ pid, query, text, replace }
	);
}

/** Return か Esc を WebLAV に送る (確認の窓の既定のボタンか、取り消し)。WebLAV が前面でなければ送らない */
export function pressKey(pid, key) {
	return jxa(
		`ObjC.import('AppKit');
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	for (let i = 0; i < 30 && ${FRONT_PID} !== args.pid; i++) delay(0.1);
	delay(0.3);
	if (${FRONT_PID} !== args.pid) throw new Error('WebLAV が前面でないので打たない');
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
	await waitFor(
		() => describeMenus(pid),
		(lines) => lines.some((line) => line.endsWith(`AXMenuItem ${title}`)),
		{
			label: `メニューに「${title}」が出る`
		}
	);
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

/**
 * Finder で `file` を選んだウィンドウを、画面の `x`・`y` (左上。`visibleArea()` の中に取る) に幅 `width` で出し、
 * そのファイルの項目のアイコンの位置と、ウィンドウの名前 (閉じるのに使う) を返す
 */
export async function revealInFinder(file, { x, y, width = 420, height = 420 }) {
	await callWithLimit('open', ['-R', file]);
	const name = file.split('/').pop();
	return waitFor(
		() =>
			jxa(
				`const finder = Application('System Events').processes.byName('Finder');
	const w = finder.windows[0];
	if (!w.exists()) return null;
	w.position = [args.x, args.y];
	w.size = [args.width, args.height];
	// リスト表示にする (⌘2)。アイコン表示では、名前の欄の上のどこにアイコンがあるかが大きさの設定で変わる
	finder.frontmost = true;
	delay(0.3);
	Application('System Events').keystroke('2', { using: 'command down' });
	delay(0.8);
	// 名前の欄 (AXTextField) を掴むと、名前の変更や文字の選択になる。アイコン (AXImage) を掴む
	let found = null;
	for (const e of w.entireContents()) {
		try {
			if ((e.value && e.value() === args.name) || e.name() === args.name) {
				const [px, py] = e.position();
				const [sw, sh] = e.size();
				if (!(sw > 0 && sh > 0)) continue;
				const hit = { window: w.name(), role: e.role(), x: px + sw / 2, y: py + sh / 2, left: px };
				if (hit.role === 'AXImage') return hit;
				found = found || hit;
			}
		} catch (error) {}
	}
	// リスト表示では、名前の欄のすぐ左にアイコンがある
	if (found && found.role === 'AXTextField') found.x = found.left - 10;
	return found;`,
				{ name, x, y, width, height }
			).catch(() => null),
		Boolean,
		{ label: `Finder に ${name} が出る`, timeout: 20_000 }
	);
}

/** Finder の名前のウィンドウを閉じる */
export function closeFinderWindow(name) {
	return jxa(
		`const finder = Application('System Events').processes.byName('Finder');
	const w = finder.windows.whose({ name: args.name })[0];
	if (w.exists()) w.buttons.whose({ subrole: 'AXCloseButton' })[0].click();`,
		{ name }
	);
}

/** WebLAV の前面のウィンドウを、画面の `x`・`y` に動かす (System Events) */
export function moveFrontWindow(pid, x, y) {
	return jxa(
		`${MAIN_MENU_PROCESS}
	process.windows[0].position = [args.x, args.y];`,
		{ pid, x, y }
	);
}

/** 前面のウィンドウを、画面の上のその場所と大きさにする */
export function placeFrontWindow(pid, { x, y, width, height }) {
	return jxa(
		`${MAIN_MENU_PROCESS}
	process.windows[0].size = [args.width, args.height];
	process.windows[0].position = [args.x, args.y];`,
		{ pid, x, y, width, height }
	);
}

/** `query` に合う要素の、画面の上での真ん中 */
export function elementCenter(pid, query) {
	return jxa(
		`${WEB}
	const el = find(args.query);
	if (!el) throw new Error('要素が無い: ' + JSON.stringify(args.query));
	const value = (name, a, b) => {
		const match = get(el, name).description.js.match(new RegExp(a + ':(-?[0-9.]+) ' + b + ':(-?[0-9.]+)'));
		if (!match) throw new Error(name + ' を読めない');
		return [Number(match[1]), Number(match[2])];
	};
	const [x, y] = value('AXPosition', 'x', 'y');
	const [w, h] = value('AXSize', 'w', 'h');
	return { x: x + w / 2, y: y + h / 2 };`,
		{ pid, query }
	);
}

/** `query` に合う要素の大きさ。AXValueGetValue は JXA から呼べないので説明から読む */
export function elementFrame(pid, query) {
	return jxa(
		`${WEB}
	const el = find(args.query);
	if (!el) throw new Error('要素が無い: ' + JSON.stringify(args.query));
	const match = get(el, 'AXSize').description.js.match(/w:(-?[0-9.]+) h:(-?[0-9.]+)/);
	if (!match) throw new Error('AXSize を読めない');
	return { width: Number(match[1]), height: Number(match[2]) };`,
		{ pid, query }
	);
}

/**
 * 画面の `from` から `to` へ、本物のマウスでドラッグする (CGEvent。haruka の scripts/input-check.swift の drag と同じ)。
 * 押し下げとドラッグにクリックの数 (kCGMouseEventClickState = 1) を付けないと、AppKit がドラッグを始めない。
 * 少しずつ動かし、行き先でしばらく留まってから離す。留まらないと、受け手がドロップを受ける前に離れる
 */
export function drag(from, to) {
	return jxa(
		`ObjC.import('CoreGraphics');
	const post = (type, x, y) => {
		const event = $.CGEventCreateMouseEvent($(), type, $.CGPointMake(x, y), $.kCGMouseButtonLeft);
		$.CGEventSetIntegerValueField(event, $.kCGMouseEventClickState, 1);
		$.CGEventPost($.kCGHIDEventTap, event);
	};
	post($.kCGEventMouseMoved, args.from.x, args.from.y);
	delay(0.15);
	post($.kCGEventLeftMouseDown, args.from.x, args.from.y);
	delay(0.25);
	for (let i = 1; i <= 40; i++) {
		const t = i / 40;
		post($.kCGEventLeftMouseDragged, args.from.x + (args.to.x - args.from.x) * t, args.from.y + (args.to.y - args.from.y) * t);
		delay(0.025);
	}
	for (let i = 0; i < 10; i++) {
		post($.kCGEventLeftMouseDragged, args.to.x, args.to.y);
		delay(0.05);
	}
	post($.kCGEventLeftMouseUp, args.to.x, args.to.y);
	delay(0.5);`,
		{ from, to }
	);
}

/**
 * 画面の点 (主画面の左上を原点にした画面全体の座標。AX の位置も CGEvent も同じ座標) に何があるかを読む。
 * どの画面の中か (`onScreen`)、いちばん上にある要素のプロセス (`pid`)、その要素から窓までの役割と名前 (`chain`) を返す。
 * ほかのアプリの窓を操作する前に、押す点が画面の中にあり、狙った窓のその要素が隠れずに出ているかを確かめるのに使う
 */
export function pointInfo(point) {
	return jxa(
		`${WEB}
	// NSScreen の枠は主画面の左下が原点なので、左上を原点にした座標に直す
	const screens = $.NSScreen.screens;
	const mainHeight = screens.objectAtIndex(0).frame.size.height;
	let onScreen = false;
	for (let i = 0; i < screens.count; i++) {
		const f = screens.objectAtIndex(i).frame;
		const top = mainHeight - (f.origin.y + f.size.height);
		if (args.x >= f.origin.x && args.x < f.origin.x + f.size.width && args.y >= top && args.y < top + f.size.height) onScreen = true;
	}
	const ref = Ref();
	if ($.AXUIElementCopyElementAtPosition($.AXUIElementCreateSystemWide(), args.x, args.y, ref) !== 0) return { onScreen, pid: null, chain: [] };
	let el = ObjC.castRefToObject(ref[0]);
	const pidRef = Ref();
	$.AXUIElementGetPid(el, pidRef);
	const chain = [];
	for (let depth = 0; el && depth < 12; depth++) {
		chain.push(str(el, 'AXRole') + ' ' + names(el).join(' | '));
		if (str(el, 'AXRole') === 'AXWindow') break;
		el = get(el, 'AXParent');
	}
	return { onScreen, pid: pidRef[0], chain };`,
		{ x: point.x, y: point.y, pid: 0 }
	);
}

/**
 * 主画面のうち、Dock とメニューバーに隠れない範囲 (左上を原点にした画面全体の座標)。
 * ほかのアプリの窓を置くときは、この中に置く (Dock の下に置くと、そこを押しても Dock に当たる)
 */
export function visibleArea() {
	return jxa(
		`ObjC.import('AppKit');
	const main = $.NSScreen.screens.objectAtIndex(0);
	const f = main.frame;
	const v = main.visibleFrame;
	return { left: v.origin.x, top: f.size.height - (v.origin.y + v.size.height), width: v.size.width, height: v.size.height };`,
		{}
	);
}
