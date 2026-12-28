/**
 * コンテンツの登録側の画面に出す場所。起点のフルパスの代わりに「共有」の
 * 名前を出し、そこから先だけを続ける (例:「教材/英検/2024」→ docs/folders.md「共有」)。
 *
 * 画面に出すだけの文字列で、パスとしては使わない。API に渡すのは絶対パスのまま。
 */
import type { components } from '#lib/api/schema.js';
import { isAdmin } from '#lib/auth.ts';
import { isLoopbackHost } from '#lib/loopback.ts';
import { pathSegments } from '#lib/relative-path.ts';
import { isWindowSession } from '#lib/window-session.ts';
import * as m from '#lib/paraglide/messages.js';

type Content = components['schemas']['AdminContentResponse'];

/**
 * ADR: ファイルの場所はパスとして読むので、区切りの前後に空白を入れない。グループの名前も混ざる階層の並び
 * (`LEVEL_SEPARATOR`) とは分ける (→ docs/ui.md「UI 全般」)。
 */
const PATH_SEPARATOR = '/';

/** 名前と、そこから先の階層 (`/` 区切り、フォルダーそのものなら空) をつなぐ。 */
export function rootLocationLabel(rootName: string, pathInRoot: string): string {
	return joinLocationLabels([rootName, ...pathSegments(pathInRoot)]);
}

/** 階層の名前を並べる。ピッカーのパンくずのように、階層ごとの名前が手元にあるとき用。 */
export function joinLocationLabels(labels: string[]): string {
	return labels.join(PATH_SEPARATOR);
}

/**
 * 「共有」を追加できる場所か。サーバーの PC から開いたときだけ
 * (→ docs/folders.md「共有」)。画面の出し分けにだけ使い、実際の可否はサーバーが決める。
 * アプリのウィンドウは、`bind` に特定のアドレスを書いてあるとループバックでないアドレスで開くので、セッションで見分ける。
 */
export function canAddRoots(
	hostname: string,
	user: { windowSession: boolean } | null | undefined
): boolean {
	return isLoopbackHost(hostname) || isWindowSession(user);
}

/** 管理者でない人も開く画面に「共有を追加...」を出すか。追加できる場所 (`canAddRoots`) から開いた管理者にだけ出す。 */
export function offersAddRoot(
	hostname: string,
	user:
		| (Pick<components['schemas']['UserResponse'], 'role'> & { windowSession: boolean })
		| null
		| undefined
): boolean {
	return isAdmin(user) && canAddRoots(hostname, user);
}

/**
 * コンテンツの場所 (`path`) の出し方。
 *
 * - 登録中の共有の中: 「名前/その先」
 * - 共有の登録を削除した後: 管理者にはフルパス、
 *   それ以外には「(見つからない共有)/その先」。起点のパスは見せない
 * - どの共有の記録にも含まれない: 管理者にはフルパス、
 *   それ以外には「(見つからない共有)」だけ (どこまでが起点か分からないため)
 */
export function contentPathLabel(content: Content, canSeeFullPath: boolean): string | null {
	if (content.path == null) return null;
	if (content.rootName != null && !content.rootDeleted && content.pathInRoot != null) {
		return rootLocationLabel(content.rootName, content.pathInRoot);
	}
	if (canSeeFullPath) return content.path;
	return rootLocationLabel(m.contents_path_root_deleted(), content.pathInRoot ?? '');
}
