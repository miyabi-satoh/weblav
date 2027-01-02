// WebLAV のウィンドウの中のページを、アクセシビリティ (AT-SPI。atspi.py) で読んで操作する。役割の名前は AT-SPI のもの
// (`link`・`button`・`heading`・`entry` など。メニューを開くボタンは `combo box`)。
// 名前は初めが合えばよい (リンクの名前には、題の後に行き先なども入る)
import os from 'node:os';
import { atspi, spawnAtspiHold } from './atspi.mjs';
import { waitFor } from './common.mjs';
import { KEY, activeWindow, appWindows, pressKeys } from './linux.mjs';

const APP_NAME = 'weblav';

/** ユーザーメニューのボタン */
export const USER_MENU = { role: 'combo box', name: os.userInfo().username };

const matches = (query) => (element) =>
	element.role === query.role && element.name.startsWith(query.name);

let holder = null;

/**
 * 読み取りを1つ、テストが終わるまでつないだままにする。
 * FIX: GTK 3 (3.24) は、キーを処理している間にアクセシビリティの最後の利用者が抜けると、解放した監視の関数を呼んで落ちる。
 * atspi.py は呼ぶたびに終わるので、次に押すキーと重なると、WebLAV が落ちる。
 */
function holdConnection() {
	if (holder) return;
	holder = spawnAtspiHold();
	holder.unref();
	process.once('exit', () => holder.kill());
}

/** アプリのウィンドウが `count` つになるまで待つ */
export const waitWindows = (count) =>
	waitFor(appWindows, (windows) => windows.length === count, {
		label: `ウィンドウが${count}つになる`
	});

/** アプリのウィンドウが前面に出るまで待つ */
const waitFront = () =>
	waitFor(activeWindow, (w) => w?.app === APP_NAME, { label: 'ウィンドウが前面に出る' });

/** ログインした後のページが出て、ウィンドウが前面に出るまで待つ。キーを打つ前に呼ぶ */
export async function waitWindowReady() {
	await waitElement(USER_MENU);
	await waitFront();
}

/** ウィンドウを開いて起動し、キーを打てるようになるまで待つ */
export async function launchWindow(ctx, options) {
	const running = await ctx.launch({ openWindowOnLaunch: true, ...options });
	await waitWindowReady();
	return running;
}

/** ウィンドウの中の、名前のある見えている要素 (`{ role, name }`) */
export async function elements() {
	holdConnection();
	return JSON.parse(await atspi(['elements', APP_NAME], { maxBuffer: 16 * 1024 * 1024 }));
}

export async function hasElement(query) {
	return (await elements()).some(matches(query));
}

/** `{ role, name }` の要素が出るまで待つ */
export function waitElement(query) {
	return waitFor(elements, (found) => found.some(matches(query)), {
		label: `${query.role}「${query.name}」が出る`,
		timeout: 20_000
	});
}

/** 名前が `name` で始まる、押して切り替える要素 (スイッチ) の役割。AT-SPI と WebKitGTK のバージョンで名前が違うので、出ているものから引く */
export async function waitSwitch(name) {
	const roles = ['switch', 'toggle button', 'check box'];
	const find = (found) =>
		found.find((element) => roles.includes(element.role) && element.name.startsWith(name));
	return find(
		await waitFor(elements, find, { label: `スイッチ「${name}」が出る`, timeout: 20_000 })
	);
}

/** 要素の大きさ (`{ width, height }`)。無ければ null */
export async function elementSize({ role, name }) {
	holdConnection();
	return JSON.parse(await atspi(['size', APP_NAME, role, name]));
}

/** スライダーなどの値。無ければ null */
export async function elementValue({ role, name }) {
	holdConnection();
	return JSON.parse(await atspi(['value', APP_NAME, role, name]));
}

/** ウィンドウの大きさ */
export const windowSize = () => elementSize({ role: 'frame', name: '' });

export async function focus(query) {
	await waitElement(query);
	await atspi(['focus', APP_NAME, query.role, query.name]);
}

/** フォーカスを移して Enter で押す (アクセシビリティの押す操作は、ページのメニューを開けない) */
export async function press(query) {
	await focus(query);
	await pressKeys(KEY.enter);
}

/** ユーザーメニューから、管理ページのサイト設定を開く */
export async function openSiteSettings() {
	await press(USER_MENU);
	await press({ role: 'menu item', name: 'Admin' });
	await press({ role: 'link', name: 'Site settings' });
}
