// 撮影用の VM (論理 1440x900・2倍) の中で、ウィンドウを場面ごとに日本語と英語で撮る (../macos-capture-run.mjs が流す)。
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { openShare, windowCount } from '../macos/fixtures.mjs';
import { callWithLimit } from '../lib/macos-call.mjs';
import {
	cancelDialog,
	createAdmin,
	jxa,
	pickAndAddRoot,
	platform,
	quit,
	sleep,
	waitDialog,
	waitFor
} from '../lib/macos.mjs';
import { placeFrontWindow, pressAppMenuItem, waitElement } from '../lib/macos-web.mjs';

const exec = promisify(execFile);
const SCREEN = { width: 1440, height: 900 };
const SCALE = 2;
const WINDOW = { width: 1200, height: 780 };
const shots = path.join(os.homedir(), 'weblav-records', 'shots');
const media = path.resolve(import.meta.dirname, '..', '..', 'target', 'e2e-media');

const DATA = {
	ja: {
		photos: '旅行の写真',
		recipes: 'レシピ',
		files: {
			'カレー.txt': '玉ねぎを炒めて、肉を加える。',
			'買い物メモ.txt': 'にんじん、牛乳、パン'
		},
		photo: '海辺.png',
		clip: '散歩.mp4',
		reload: ['表示', 'ページを再読み込み'],
		close: ['ウインドウ', 'ウインドウを閉じる']
	},
	en: {
		photos: 'Travel Photos',
		recipes: 'Recipes',
		files: {
			'Curry.txt': 'Fry the onions, then add the meat.',
			'Shopping.txt': 'Carrots, milk, bread'
		},
		photo: 'Seaside.png',
		clip: 'Walk.mp4',
		reload: ['View', 'Reload Page'],
		close: ['Window', 'Close Window']
	}
};

const WINDOW_LIST = `
	ObjC.import('CoreGraphics');
	ObjC.bindFunction('CFBridgingRelease', ['id', ['void *']]);
	const list = () => ObjC.deepUnwrap($.CFBridgingRelease($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0))).filter((w) => w.kCGWindowOwnerPID === args.pid);
`;

/** 画面に出ている、いちばん手前のウィンドウ。`dialog` なら OS の窓 (ふつうのウィンドウより上の層に出る) */
function frontWindow(pid, dialog) {
	return jxa(
		`${WINDOW_LIST}
	const w = list().find((w) => w.kCGWindowLayer > 0 === args.dialog && w.kCGWindowBounds.Width > 300);
	return w ? { id: w.kCGWindowNumber, width: w.kCGWindowBounds.Width, height: w.kCGWindowBounds.Height } : null;`,
		{ pid, dialog }
	);
}

async function checkSize(file, { width, height }) {
	const png = await fs.readFile(file);
	const actual = [png.readUInt32BE(16), png.readUInt32BE(20)];
	if (actual[0] !== width * SCALE || actual[1] !== height * SCALE)
		throw new Error(`${path.basename(file)}: 画像の大きさが違います (${actual.join('x')})`);
	console.log(`撮りました: ${path.basename(file)} (${actual.join('x')})`);
}

async function shootWindow(running, name, { dialog = false } = {}) {
	// 部品にマウスが重なった見た目を写さない
	await jxa(
		`ObjC.import('CoreGraphics'); $.CGWarpMouseCursorPosition($.CGPointMake(args.width - 1, args.height - 1));`,
		SCREEN
	);
	// 表示の切り替えの動きが終わるのを待つ
	await sleep(1500);
	const window = await frontWindow(running.pid, dialog);
	if (!window) throw new Error(`${name}: ウィンドウがありません`);
	const file = path.join(shots, `${name}.png`);
	await callWithLimit('screencapture', ['-x', '-o', '-l', String(window.id), file]);
	await checkSize(file, window);
}

// メニューバーのアイコン (icon)。値の読み方は ../lib/macos-web.mjs の elementCenter と同じ
const ICON = `
	ObjC.import('ApplicationServices');
	const get = (el, n) => { const ref = Ref(); return $.AXUIElementCopyAttributeValue(el, $(n), ref) === 0 ? ObjC.castRefToObject(ref[0]) : null; };
	const first = (el) => { const kids = el && get(el, 'AXChildren'); return kids && kids.count > 0 ? kids.objectAtIndex(0) : null; };
	const icon = first(get($.AXUIElementCreateApplication(args.pid), 'AXExtrasMenuBar'));
`;

/** メニューバーのアイコンのメニューを開いたまま、メニューとその上のアイコンを撮る */
async function shootMenu(running, name) {
	const file = path.join(shots, `${name}.png`);
	// 開いている間は押した側に返らないことがあるので、待たずに撮り、閉じてから受け取る
	const press = jxa(`${ICON} $.AXUIElementPerformAction(icon, $('AXPress'));`, {
		pid: running.pid
	});
	press.catch(() => {});
	try {
		const menu = await waitFor(
			() =>
				jxa(
					`${ICON}
	const menu = first(icon);
	if (!menu) return null;
	const pair = (n) => get(menu, n).description.js.match(/[xw]:(-?[0-9.]+) [yh]:(-?[0-9.]+)/).slice(1).map(Number);
	const [x, y] = pair('AXPosition');
	const [width, height] = pair('AXSize');
	return width > 0 ? { x, y, width, height } : null;`,
					{ pid: running.pid }
				),
			Boolean,
			{ label: 'メニューが開く' }
		);
		await sleep(500);
		// 左隣に並ぶ、VM のゲストエージェントが画面を使っている印は入れない
		const x = Math.floor(menu.x) - 2;
		const area = {
			width: Math.ceil(menu.width) + 22,
			height: Math.ceil(menu.y + menu.height) + 20
		};
		await callWithLimit('screencapture', ['-x', file]);
		await exec('sips', [
			...['-c', String(area.height * SCALE), String(area.width * SCALE)],
			...['--cropOffset', '0', String(x * SCALE), file]
		]);
		await checkSize(file, area);
	} finally {
		await jxa(`Application('System Events').keyCode(53);`);
		await press;
	}
}

async function capture(lang, scenes) {
	const data = DATA[lang];
	const base = path.join(os.homedir(), 'Documents');
	for (const name of [data.photos, data.recipes])
		await fs.mkdir(path.join(base, name), { recursive: true });
	await fs.copyFile(path.join(media, 'photo.png'), path.join(base, data.photos, data.photo));
	await fs.copyFile(path.join(media, 'clip.mp4'), path.join(base, data.photos, data.clip));
	for (const [name, text] of Object.entries(data.files))
		await fs.writeFile(path.join(base, data.recipes, name), text);

	// ウィンドウの中・アプリのメニュー・OS の窓は、アプリごとの言語の設定で決まる
	await exec('defaults', ['write', 'com.amiiby.weblav', 'AppleLanguages', '-array', lang]);
	// 前の言語で開いたときの Cookie も消えるよう、テストと同じ始め方をする
	const running = await platform.launch({ trayLanguage: lang, openWindowOnLaunch: true });
	try {
		await waitFor(
			() => windowCount(running),
			(count) => count > 0,
			{ label: 'ウィンドウが出る' }
		);
		await createAdmin(running);
		for (const name of [data.photos, data.recipes])
			await pickAndAddRoot(running, path.join(base, name));
		await placeFrontWindow(running.pid, {
			x: (SCREEN.width - WINDOW.width) / 2,
			y: (SCREEN.height - WINDOW.height) / 2,
			...WINDOW
		});
		await pressAppMenuItem(running.pid, ...data.reload);
		await waitElement(running.pid, {
			role: 'AXLink',
			name: data.recipes,
			contains: true
		});
		if (scenes.includes('window')) await shootWindow(running, `window-${lang}`);
		if (scenes.includes('share')) {
			await openShare(running, data.recipes);
			await shootWindow(running, `share-${lang}`);
		}
		if (scenes.includes('folder-dialog')) {
			// 取り消すまで返らない
			const picked = running.api.pick();
			picked.catch(() => {});
			await waitDialog(running);
			await shootWindow(running, `folder-dialog-${lang}`, { dialog: true });
			await cancelDialog(running.pid);
			await picked;
		}
		if (scenes.includes('menu-bar')) {
			await pressAppMenuItem(running.pid, ...data.close);
			await shootMenu(running, `menu-bar-${lang}`);
		}
	} catch (error) {
		// アプリを止める前の画面を残す
		await callWithLimit('screencapture', ['-x', path.join(shots, '..', 'failure-scene.png')]).catch(
			() => {}
		);
		throw error;
	} finally {
		await quit(running);
	}
	// 次の言語の絵に、この言語のフォルダーを写さない
	for (const name of [data.photos, data.recipes])
		await fs.rm(path.join(base, name), { recursive: true });
}

await fs.mkdir(shots, { recursive: true });
for (const lang of ['ja', 'en']) await capture(lang, process.argv.slice(2));
