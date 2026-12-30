// ビルドと確認を分けて流すときに、古いアプリで確認しないための判定 (→ e2e/README.md「ビルドと確認を分ける」)。
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);
const defaultRoot = path.resolve(import.meta.dirname, '..', '..');

/** ほかのソースから作るもの。`just ci` が同じ中身で書き直して更新時刻だけが変わるので、元のソースのほうを見る */
const GENERATED = /^(\.sqlx\/|openapi\.json$|frontend\/src\/lib\/api\/schema\.d\.ts$)/;
/** 変えてもアプリの中身が変わらないもの */
const TEST_OR_TOOL = /^(e2e|frontend\/e2e|tests|\.claude)\/|\.spec\.ts$|^justfile$/;
/** 確認の道具の置き場にあっても、確かめ用のアプリの名前と識別子になるもの */
const CHECK_APPS = 'e2e/lib/check-apps.mjs';

/**
 * 変えたら、アプリを作り直してから確認するファイルか (リポジトリからの、`/` 区切りのパス)。
 * 知らないファイルは作り直す側に入れる。文書のうち、マニュアルと画面のソースの中のもの (AI への依頼文など) は、アプリに入る
 */
export function needsRebuild(file) {
	if (file === CHECK_APPS) return true;
	if (GENERATED.test(file) || TEST_OR_TOOL.test(file)) return false;
	return !file.endsWith('.md') || /^(docs\/manual|frontend\/src)\//.test(file);
}

/** パスを NUL 区切りで出す git のコマンドを流し、作り直しが要るファイルだけを返す */
export async function gitFilesNeedingRebuild(args, root = defaultRoot) {
	const { stdout } = await execFileAsync('git', args, { cwd: root, maxBuffer: 16 * 1024 * 1024 });
	return stdout.split('\0').filter((file) => file && needsRebuild(file));
}

const stampPath = (recipe, root) => path.join(root, 'target', 'build-stamps', recipe);

/** 作り直しが要るファイルのうち今あるものと、その更新時刻 */
async function readSources(root) {
	const files = await gitFilesNeedingRebuild(
		['ls-files', '-z', '--cached', '--others', '--exclude-standard'],
		root
	);
	const sources = new Map();
	for (const file of files) {
		// 消してまだステージしていないファイルは、一覧に残っていても無い
		const stat = await fs.stat(path.join(root, file)).catch(() => null);
		if (stat) sources.set(file, stat.mtime);
	}
	return sources;
}

/**
 * `recipe` (just のレシピ) のビルドを始めた時刻 (ファイルの更新時刻) と、そのときのソースの一覧を控える。
 * 始めた時刻にするのは、ビルドの途中で保存した変更も見つけるため。
 * 前のビルドの印は消す。途中で落ちたときに、前のビルドを新しいものと取り違えないため
 */
export async function startBuild(recipe, root = defaultRoot) {
	const stamp = stampPath(recipe, root);
	const startedAt = new Date();
	await fs.mkdir(path.dirname(stamp), { recursive: true });
	await fs.rm(stamp, { force: true });
	await fs.writeFile(`${stamp}.started`, [...(await readSources(root)).keys()].join('\0'));
	await fs.utimes(`${stamp}.started`, startedAt, startedAt);
}

/** ビルドができたので、始めた時刻のままの印を置く */
export async function finishBuild(recipe, root = defaultRoot) {
	const stamp = stampPath(recipe, root);
	await fs.rename(`${stamp}.started`, stamp);
}

/** `recipe` のビルドが無いか、そのビルドを始めた後にアプリのソースが変わっていれば投げる */
export async function assertBuildIsCurrent(recipe, root = defaultRoot) {
	const hint = `just ${recipe} で作り直してください`;
	const stamp = stampPath(recipe, root);
	const built = await fs.stat(stamp).catch(() => null);
	if (!built) throw new Error(`just ${recipe} で作り終えた記録がありません。${hint}`);
	const before = new Set((await fs.readFile(stamp, 'utf8')).split('\0'));
	const now = await readSources(root);
	const gone = [...before].find((file) => file && !now.has(file));
	// 名前を変えたファイルは更新時刻が変わらないので、一覧に無かったことでも見る
	const changed = [...now].find(([file, mtime]) => !before.has(file) || mtime > built.mtime)?.[0];
	if (!gone && !changed) return;
	throw new Error(
		`ビルドを始めた時刻 (${built.mtime.toLocaleString()}) の後に ${gone ? `${gone} が消えています` : `${changed} が変わっています`}。` +
			`古いアプリで確認しないよう止めます。${hint}`
	);
}
