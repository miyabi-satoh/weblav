// JXA の台本で共通する断片。
export const AX_IMPORTS = `	ObjC.import('AppKit');
	ObjC.import('ApplicationServices');`;

/** `args.pid` のプロセスを System Events で `process` に取る */
export const MAIN_MENU_PROCESS = `	const process = Application('System Events').processes.whose({ unixId: args.pid })[0];`;

/** アクセシビリティの属性を読む関数 `name(el, attribute)` を定める行 */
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
