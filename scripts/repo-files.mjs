// 表記の検査 (check-*.mjs) が見るファイルを集める。
import { readdirSync, statSync } from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');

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
