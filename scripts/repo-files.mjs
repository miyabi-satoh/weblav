// 表記の検査 (check-*.mjs) で共通の、見るファイルの集め方・行ごとの探し方・知らせ方。
import { readFileSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';

export const root = path.resolve(import.meta.dirname, '..');

/**
 * リポジトリからのパス `relative` (ファイルかフォルダー) が指すファイルを返す。フォルダーなら、その下で `extensions` に合うもの。
 * 返すパスはリポジトリからの `/` 区切り。
 */
export function repoFiles(relative, extensions) {
	const absolute = path.join(root, relative);
	if (!statSync(absolute).isDirectory()) return [relative];
	return readdirSync(absolute, { recursive: true })
		.map((entry) => `${relative}/${entry.split(path.sep).join('/')}`)
		.filter((entry) => extensions.test(entry));
}

/** `files` (`repoFiles` の返すパス) を1行ずつ `matchesIn(line)` に渡し、返った一致 (`matchAll` のもの) を `<パス>:<行>: <一致した文字>` で返す */
export function scanLines(files, matchesIn) {
	return files.flatMap((file) =>
		readFileSync(path.join(root, file), 'utf8')
			.split('\n')
			.flatMap((line, index) =>
				[...matchesIn(line)].map((match) => `${file}:${index + 1}: ${match[0]}`)
			)
	);
}

/** `violations` があれば、`message` を添えて知らせ、失敗で終わる */
export function reportViolations(message, violations) {
	if (violations.length === 0) return;
	console.error(message);
	for (const violation of violations) console.error(`  ${violation}`);
	process.exit(1);
}
