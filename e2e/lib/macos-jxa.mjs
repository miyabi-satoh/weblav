// JXA の台本で共通する断片。
export const AX_IMPORTS = `	ObjC.import('AppKit');
	ObjC.import('ApplicationServices');`;

/** 読めなかったことを伝えるエラーの文の頭。`jxa` が見て、待ち続けてよいエラーにする */
export const AX_UNREADABLE = 'AX を読めない';

/**
 * アクセシビリティの属性を読む関数 `read(el, attribute)` と、子の要素を配列で返す `readKids(el)`・文字列を読む `readText(el, attribute)` を
 * 定める。値が無ければ null (配列なら空) を返し、読めなければエラーのコードと、戻るまでにかかった時間 (`macos-hang.mjs` が見る) を付けて投げる。数を数えるときや、無いことを確かめるときに、
 * 読めなかったのを「無い」と取り違えないため
 */
export const AX_STRICT = `	const read = (el, attribute) => {
		const ref = Ref();
		const started = Date.now();
		const code = $.AXUIElementCopyAttributeValue(el, $(attribute), ref);
		if (code === 0) return ObjC.castRefToObject(ref[0]);
		// 値が無い (kAXErrorNoValue) か、その要素には無い属性 (kAXErrorAttributeUnsupported)
		if (code === -25212 || code === -25205) return null;
		throw new Error('${AX_UNREADABLE}: ' + attribute + ' (' + code + ', ' + (Date.now() - started) + 'ms)');
	};
	const readText = (el, attribute) => { const v = read(el, attribute); return v && v.isKindOfClass($.NSString) ? v.js : null; };
	const readList = (el, attribute) => { const v = read(el, attribute); const out = []; for (let i = 0; v && i < v.count; i++) out.push(v.objectAtIndex(i)); return out; };
	const readKids = (el) => readList(el, 'AXChildren');`;

/**
 * `args.pid` のアプリのメニュー (メニューバー) を、アクセシビリティから直に読む `appMenus()` を定める。`{ title, items }` の配列で、
 * 先頭はシステムの Apple のメニュー。
 * ADR: System Events を通さない。macOS 27 は、読まれる側のアプリが相手のプロセスごとに可否を決め、一度断ると続けて断ることがある。
 * System Events は動き続けるので失敗が重なるが、`osascript` は毎回新しいプロセスなので、断られても次は読める
 */
export const APP_MENU = `${AX_IMPORTS}
${AX_STRICT}
	const appMenus = () => {
		const bar = read($.AXUIElementCreateApplication(args.pid), 'AXMenuBar');
		if (!bar) throw new Error('${AX_UNREADABLE}: アプリのメニューが無い');
		return readKids(bar).map((el) => ({ title: readText(el, 'AXTitle') ?? '', items: readKids(el).flatMap(readKids) }));
	};`;

/** アクセシビリティの属性を読む関数 `name(el, attribute)` を定める行。読めなければ null を返す */
export function axGet(name) {
	return `	const ${name} = (el, attribute) => { const ref = Ref(); return el && $.AXUIElementCopyAttributeValue(el, $(attribute), ref) === 0 ? ObjC.castRefToObject(ref[0]) : null; };`;
}

/** 子の要素を配列で返す関数 `name(el)` を定める行。`get` は `axGet` で定めた関数の名前 */
export function axChildren(name, get) {
	return `	const ${name} = (el) => { const v = ${get}(el, 'AXChildren'); const out = []; for (let i = 0; v && i < v.count; i++) out.push(v.objectAtIndex(i)); return out; };`;
}

/** `args.pid` のアプリを前面にして、前面になるのを3秒まで待つ `bringFront()` 、前面かを読む `isFront()`、前面のアプリのプロセス番号を読む `frontPid()` を定める (AppKit を読み込んだ中で使う) */
export const BRING_FRONT = `	const frontPid = () => $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
	const isFront = () => frontPid() === args.pid;
	const activate = () => $.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
	const bringFront = () => { activate(); for (let i = 0; i < 30 && !isFront(); i++) delay(0.1); };`;

/** 画面に出ているウィンドウの一覧 (WindowServer が持つもの) を読む `windowList()` を定める */
export const WINDOW_LIST = `	ObjC.import('CoreGraphics');
	ObjC.bindFunction('CFBridgingRelease', ['id', ['void *']]);
	const windowList = () => {
		const list = ObjC.deepUnwrap($.CFBridgingRelease($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0)));
		if (!Array.isArray(list)) throw new Error('ウィンドウの一覧を読めない');
		return list;
	};`;

/** 確かめ用のアプリ (`args.app`) を、`config` の設定で開き、終わるまで待つ `openWith(config)` を定める。`{ error, pid }` を返す */
export const OPEN_WITH = `	const openWith = (config) => {
		let done = false;
		let error = null;
		let pid = null;
		$.NSWorkspace.sharedWorkspace.openApplicationAtURLConfigurationCompletionHandler(
			$.NSURL.fileURLWithPath(args.app), config, (app, failure) => {
				if (failure && !failure.isNil()) error = failure.localizedDescription.js;
				else pid = app.processIdentifier;
				done = true;
			});
		for (let i = 0; !done && i < 300; i++) $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.1));
		return { error: done ? error : 'timed out', pid };
	};`;
