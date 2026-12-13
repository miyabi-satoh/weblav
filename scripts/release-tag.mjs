// 配るバージョンを、そのバージョンのタグと食い違うコミットから作らないための確かめ
// (scripts/release-mac.mjs・scripts/msix.mjs の --store。→ docs/distribution.md「バージョンとタグ」)。
import { execFileSync } from 'node:child_process';

function git(args) {
	return execFileSync('git', args, { encoding: 'utf8' }).trim();
}

/**
 * `v<version>` のタグがもう有れば、今のコミットがそのタグのコミットであることを確かめる。
 * タグはバージョンごとに1つで、どの OS の配るバージョンもそのタグから作るため。
 * タグがまだ無いとき (そのバージョンを初めて出すとき) は通す。
 */
export function checkVersionTag(version) {
	const tag = `v${version}`;
	// ほかのマシンで付けたタグも見るため、GitHub のタグを取ってくる
	execFileSync('git', ['fetch', '--quiet', '--tags', 'origin'], { stdio: 'inherit' });
	let tagged;
	try {
		tagged = git(['rev-parse', '--verify', '--quiet', `refs/tags/${tag}^{commit}`]);
	} catch {
		return;
	}
	const head = git(['rev-parse', 'HEAD']);
	if (tagged !== head) {
		throw new Error(
			`${tag} のタグは ${tagged.slice(0, 8)} に付いていて、今のコミット (${head.slice(0, 8)}) と違います。` +
				'同じバージョンはタグのコミットから作るので、タグのコミットに移るか、Cargo.toml のバージョンを上げてください'
		);
	}
}
