// WebLAV のウィンドウの中のページを、アクセシビリティ (AT-SPI。atspi.py) で読んで操作する。役割の名前は AT-SPI のもの
// (`link`・`button`・`heading`・`entry` など。メニューを開くボタンは `combo box`)。
// 名前は初めが合えばよい (リンクの名前には、題の後に行き先なども入る)
import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';
import { waitFor } from './common.mjs';
import { KEY, pressKeys } from './linux.mjs';

const execFileAsync = promisify(execFile);
const ATSPI = path.join(import.meta.dirname, 'atspi.py');
const APP_NAME = 'weblav';

const matches = (query) => (element) =>
	element.role === query.role && element.name.startsWith(query.name);

/** ウィンドウの中の、名前のある見えている要素 (`{ role, name }`) */
export async function elements() {
	const { stdout } = await execFileAsync('python3', [ATSPI, 'elements', APP_NAME], {
		maxBuffer: 16 * 1024 * 1024
	});
	return JSON.parse(stdout);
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

export async function focus(query) {
	await waitElement(query);
	await execFileAsync('python3', [ATSPI, 'focus', APP_NAME, query.role, query.name]);
}

/** フォーカスを移して Enter で押す (アクセシビリティの押す操作は、ページのメニューを開けない) */
export async function press(query) {
	await focus(query);
	await pressKeys(KEY.enter);
}
