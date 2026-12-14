// 画面の折り返しと placeholder が ui-preferences の決まりから外れたものを検出する。
// Node で書いているのは Windows でも `just lint` から動かすため。

import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(import.meta.dirname, '..');
const layout = 'frontend/src/routes/layout.css';
// 文書の全体を指す要素。`:is(body, h1)` や `html.dark` のように、どこに含まれていても全体に当たる。
const wholeDocument = /(?:^|[\s,(>+~])(?:html|body|:root|\*)(?![\w-])/;

export function checkText(file, source) {
	const violations = [];
	const report = (index, rule) =>
		violations.push(`${file}:${source.slice(0, index).split('\n').length}: ${rule}`);
	// コメントを空白に置き換えて位置を保つ。
	const text = source.replace(/\/\*[\s\S]*?\*\/|<!--(?:[\s\S]*?)-->/g, (comment) =>
		comment.replace(/[^\n]/g, ' ')
	);
	if (file.endsWith('.svelte')) {
		for (const match of text.matchAll(/\bplaceholder\s*=/g)) report(match.index, 'placeholder');
	}
	for (const match of text.matchAll(
		/\btext-(?:balance|pretty)\b|\btext-wrap\s*:\s*(?:balance|pretty)\b/g
	)) {
		report(match.index, match[0]);
	}
	for (const match of text.matchAll(/\bauto-phrase\b/g)) {
		if (file !== layout) {
			report(match.index, 'auto-phrase outside layout.css');
			continue;
		}
		const before = text.slice(0, match.index);
		const open = before.lastIndexOf('{');
		const selector = before
			.slice(Math.max(before.lastIndexOf('}', open), before.lastIndexOf('{', open - 1)) + 1, open)
			.trim();
		if (
			!/word-break\s*:\s*$/.test(before.slice(open + 1)) ||
			wholeDocument.test(selector.replace(/:lang\([^)]*\)|\[[^\]]*\]/g, ' ')) ||
			/(?:^|,)\s*:lang\([^)]*\)\s*(?:,|$)/.test(selector)
		) {
			report(match.index, 'auto-phrase selector');
		}
	}
	return violations;
}

export function checkFiles() {
	const base = 'frontend/src';
	return readdirSync(path.join(root, base), { recursive: true })
		.map((entry) => `${base}/${entry.split(path.sep).join('/')}`)
		.filter(
			(file) => /\.(svelte|ts|css)$/.test(file) && !file.startsWith(`${base}/lib/components/ui/`)
		)
		.flatMap((file) => checkText(file, readFileSync(path.join(root, file), 'utf8')));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
	const errors = checkFiles();
	if (errors.length) {
		console.error(errors.join('\n'));
		process.exitCode = 1;
	}
}
