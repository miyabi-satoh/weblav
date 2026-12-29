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

/**
 * 変えたら、アプリを作り直してから確認するファイルか (リポジトリからの、`/` 区切りのパス)。
 * 知らないファイルは作り直す側に入れる。文書のうち `docs/manual/` だけは、アプリに入る
 */
export function needsRebuild(file) {
	if (GENERATED.test(file) || TEST_OR_TOOL.test(file)) return false;
	return !file.endsWith('.md') || file.startsWith('docs/manual/');
}

/** パスを NUL 区切りで出す git のコマンドを流し、作り直しが要るファイルだけを返す */
export async function gitFilesNeedingRebuild(args, root = defaultRoot) {
	const { stdout } = await execFileAsync('git', args, { cwd: root, maxBuffer: 16 * 1024 * 1024 });
	return stdout.split('\0').filter((file) => file && needsRebuild(file));
}

const stampPath = (recipe, root) => path.join(root, 'target', 'build-stamps', recipe);

/**
 * `recipe` (just のレシピ) のビルドを始めた時刻を控える。始めた時刻にするのは、ビルドの途中で保存した変更も見つけるため。
 * 前のビルドの印は消す。途中で落ちたときに、前のビルドを新しいものと取り違えないため
 */
export async function startBuild(recipe, root = defaultRoot) {
	const stamp = stampPath(recipe, root);
	await fs.mkdir(path.dirname(stamp), { recursive: true });
	await fs.rm(stamp, { force: true });
	await fs.writeFile(`${stamp}.started`, '');
}

/** ビルドができたので、始めた時刻のままの印を置く */
export async function finishBuild(recipe, root = defaultRoot) {
	const stamp = stampPath(recipe, root);
	await fs.rename(`${stamp}.started`, stamp);
}

/** `recipe` のビルドが無いか、そのビルドを始めた後にアプリのソースが変わっていれば投げる */
export async function assertBuildIsCurrent(recipe, root = defaultRoot) {
	const hint = `just ${recipe} で作り直してください`;
	const built = await fs.stat(stampPath(recipe, root)).catch(() => null);
	if (!built) throw new Error(`just ${recipe} で作り終えた記録がありません。${hint}`);
	const files = await gitFilesNeedingRebuild(
		['ls-files', '-z', '--cached', '--others', '--exclude-standard'],
		root
	);
	for (const file of files) {
		// 消したファイルは一覧に残っていても読めない。消したのは変更なので、作り直してもらう
		const changedAt = (await fs.stat(path.join(root, file)).catch(() => null))?.mtime;
		if (changedAt && changedAt <= built.mtime) continue;
		throw new Error(
			`ビルドを始めた時刻 (${built.mtime.toLocaleString()}) の後に ${file} が${changedAt ? `変わっています (${changedAt.toLocaleString()})` : '消えています'}。` +
				`古いアプリで確認しないよう止めます。${hint}`
		);
	}
}
