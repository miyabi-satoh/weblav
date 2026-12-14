// JXA の台本で共通する断片。
export const AX_IMPORTS = `	ObjC.import('AppKit');
	ObjC.import('ApplicationServices');`;

/** `args.pid` のプロセスを System Events で `process` に取る */
export const MAIN_MENU_PROCESS = `	const process = Application('System Events').processes.whose({ unixId: args.pid })[0];`;

/** 保存・選択の窓で「場所へ移動」を開く (`guard`・`se` を定めた中で使う) */
export const GO_TO_PATH = `		guard('始める前');
		se.keystroke('g', { using: ['command down', 'shift down'] });
		delay(1);`;

/** アクセシビリティの属性を読む関数 `name(el, attribute)` を定める行 */
export function axGet(name) {
	return `	const ${name} = (el, attribute) => { const ref = Ref(); return el && $.AXUIElementCopyAttributeValue(el, $(attribute), ref) === 0 ? ObjC.castRefToObject(ref[0]) : null; };`;
}

/** 前面のアプリのプロセス番号を読む式 */
export const FRONT_PID = '$.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier';
