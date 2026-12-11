import { asset } from '$app/paths';
import type { PageLoad } from './$types';

/** 条文。同じ条文は一覧の中で1つにまとめてあり、パッケージからは添え字で指す。 */
export interface LicenseText {
	/** SPDX の識別子 (例: `MIT`)。 */
	id: string;
	/** 見出しに出す名前。 */
	name: string;
	/** 著作権表示を含む本文。 */
	text: string;
}

/** 配っているソフトウェアに入っているパッケージ。同じ名前の違う版は1つにまとめてある。 */
export interface LicensePackage {
	name: string;
	versions: string[];
	/** 宣言しているライセンスの式 (例: `MIT OR Apache-2.0`)。 */
	license: string;
	/** ソースの置き場所。持たないパッケージもある。 */
	repository: string | null;
	/** `LicenseList.texts` の添え字。 */
	texts: number[];
}

/** 画面が読む一覧 (scripts/license-display.mjs が作る。→ docs/third-party-licenses.md)。 */
export interface LicenseList {
	texts: LicenseText[];
	/** 名前の順。 */
	packages: LicensePackage[];
}

// どちらもビルドのたびに作る静的ファイルなので、API ではなくそのまま取る (→ docs/third-party-licenses.md)。
// Rust の分は static/ に作るが git 管理外で、まだ作っていない clone では型の候補に入らない。画面の分はビルドで書き出すので、いつも候補に入らない。
const FILES = {
	rust: asset('third-party-licenses/rust.json' as Parameters<typeof asset>[0]),
	npm: asset('third-party-licenses/npm.json' as Parameters<typeof asset>[0])
} as const;

export const load: PageLoad = async ({ fetch }) => {
	const [rust, npm] = await Promise.all([
		fetchLicenses(fetch, FILES.rust),
		fetchLicenses(fetch, FILES.npm)
	]);
	return { rust, npm };
};

/**
 * 一覧を取る。取れなければ `null`。
 *
 * 開発サーバーにはビルドで作る分 (npm) が無く、Rust の分もビルドを一度も流していなければ無いので、欠けてもページは出す。
 */
async function fetchLicenses(
	fetch: typeof globalThis.fetch,
	path: string
): Promise<LicenseList | null> {
	try {
		const response = await fetch(path);
		if (!response.ok) return null;
		return (await response.json()) as LicenseList;
	} catch {
		return null;
	}
}
