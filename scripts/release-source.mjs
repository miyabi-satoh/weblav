// 版を作る元のコミットを git から読む。コミットの数 (ビルド番号) と、配るバージョンを作ってよいコミットかの確かめ
// (scripts/release-mac.mjs・scripts/msix.mjs の --store。→ docs/distribution.md「バージョンとタグ」)。
// 確かめで止めるときは理由を書いた Error を投げる。
import { execFileSync } from 'node:child_process';

function git(args) {
	return execFileSync('git', args, { encoding: 'utf8' }).trim();
}

/** 今のコミットまでのコミットの数。build.rs が実行ファイルに入れる値と同じ数え方 (→ docs/distribution.md「バージョンとビルド番号」)。 */
export function commitCount() {
	return git(['rev-list', '--count', 'HEAD']);
}

/** 手元の変更が入っていたり履歴が浅かったりすると、どのコミットの版か分からなくなる (画面に出すビルド番号はコミットの数)。 */
export function checkCleanTree() {
	if (git(['status', '--porcelain']) !== '') {
		throw new Error('コミットしていない変更があります。配る版はコミットした状態から作ります');
	}
	if (git(['rev-parse', '--is-shallow-repository']) === 'true') {
		throw new Error(
			'履歴が浅い clone です。ビルド番号を数えられないので、git fetch --unshallow してから流してください'
		);
	}
}

// GitHub にある `v<version>` のタグのコミット。無ければ undefined。
// 手元のタグは古いことがあるので見ない。注釈付きのタグは ^{} の行がコミットを指す
function remoteTagCommit(tag) {
	let output;
	try {
		output = git(['ls-remote', 'origin', `refs/tags/${tag}`, `refs/tags/${tag}^{}`]);
	} catch {
		throw new Error('GitHub のタグを読めません。原因は上の git の出力にあります');
	}
	const lines = output
		.split('\n')
		.filter(Boolean)
		.map((line) => line.split('\t'));
	const peeled = lines.find(([, ref]) => ref.endsWith('^{}'));
	return (peeled ?? lines[0])?.[0];
}

/**
 * 配るバージョンを作ってよいコミットかを確かめる。通るのは次のどちらか。
 * - GitHub にある `v<version>` のタグのコミット。タグはバージョンごとに1つで、どの OS の配るバージョンも
 *   そのタグから作るため (タグを checkout した、ブランチの外の状態でよい)。
 * - タグがまだ無いバージョンで、GitHub と同じ main か release/<バージョン> のブランチ (CI を通ったコミット)。
 */
export function checkReleaseSource(version) {
	checkCleanTree();
	const tag = `v${version}`;
	const head = git(['rev-parse', 'HEAD']);
	const tagged = remoteTagCommit(tag);
	if (tagged === head) {
		return;
	}
	if (tagged) {
		throw new Error(
			`${tag} のタグは ${tagged.slice(0, 8)} に付いていて、今のコミット (${head.slice(0, 8)}) と違います。` +
				`同じバージョンはタグのコミットから作るので、git checkout ${tag} で移るか、Cargo.toml のバージョンを上げてください`
		);
	}
	const branch = git(['branch', '--show-current']);
	if (branch !== 'main' && !branch.startsWith('release/')) {
		throw new Error(
			`main でも release/<バージョン> でもない (${branch || 'ブランチの外'}) ので止めました`
		);
	}
	// release のブランチの名前は却下されたバージョンで、Cargo.toml は上げた後のバージョンなので、名前の数は比べない。
	// 手元のブランチが GitHub と違うと、CI を通っていないコミットや、遅れた版から作ることになる
	try {
		execFileSync('git', ['fetch', '--quiet', 'origin', branch], { stdio: 'inherit' });
	} catch {
		throw new Error(
			`GitHub の ${branch} を取れません。push していないか、上の git の出力の理由です`
		);
	}
	if (head !== git(['rev-parse', `origin/${branch}`])) {
		throw new Error(
			`手元の ${branch} が GitHub の ${branch} と違います。遅れていれば git pull --ff-only、push していないコミットがあれば PR で入れてから流してください`
		);
	}
}
