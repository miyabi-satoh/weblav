import { resolve } from '$app/paths';
import { htmlPagesHref } from '#lib/api/urls.ts';
import type { components } from '#lib/api/schema.js';
import { isLinksFileName } from '#lib/file-kind.ts';
import { linksFileHref } from '#lib/links-file.ts';

type Content = Pick<
	components['schemas']['AdminContentResponse'],
	| 'id'
	| 'type'
	| 'parentId'
	| 'url'
	| 'fileName'
	| 'listView'
	| 'htmlPages'
	| 'visibility'
	| 'createdBy'
>;

/** 閲覧画面での開き先。`external` は、閲覧画面と同じく別のタブで開くもの (外のサイトと、HTML ページとして開くフォルダー)。 */
export type ContentViewHref = { href: string; external: boolean };

/** `view` を開くリンクに、`href` と一緒に付ける属性。 */
export function contentViewLinkAttrs(view: ContentViewHref): { target?: '_blank'; rel?: string } {
	return view.external ? { target: '_blank', rel: 'external noopener noreferrer' } : {};
}

function parentHref(content: Content): string {
	return content.parentId == null
		? resolve('/')
		: resolve('/groups/[id]', { id: String(content.parentId) });
}

/**
 * 編集ページと管理画面の一覧から、そのコンテンツを閲覧画面で開く先 (→ docs/ui.md「UI 全般」)。
 * 閲覧側での見え方を確かめるため、そのコンテンツが並ぶ一覧 (入っているグループ、ルート直下ならホーム) を開く。
 * 操作している人の一覧に並ばないもの (「非表示」・他人の「作成者のみ」) は、上を開いても見えないので、それ自体を開く。
 *
 * @param userId 操作しているユーザー。
 */
export function contentViewHref(content: Content, userId: number | undefined): ContentViewHref {
	const listed =
		content.visibility !== 'hidden' &&
		(content.visibility !== 'private' || content.createdBy === userId);
	return listed ? { href: parentHref(content), external: false } : contentSelfHref(content);
}

/** そのコンテンツ自体の開き先。閲覧画面の一覧が行ごとに開く先と揃える (→ content-list.svelte)。 */
export function contentSelfHref(content: Content): ContentViewHref {
	const id = String(content.id);
	switch (content.type) {
		case 'group':
			return { href: resolve('/groups/[id]', { id }), external: false };
		// 一覧の表示を使うフォルダーは、閲覧画面と同じくそちらを開く (→ docs/folders.md「3つの見せ方」)。
		case 'folder':
			if (content.htmlPages) return { href: htmlPagesHref(content.id), external: true };
			return {
				href: content.listView
					? resolve('/archives/[id]', { id })
					: resolve('/folders/[id]', { id }),
				external: false
			};
		case 'link':
			return { href: content.url ?? resolve('/'), external: content.url != null };
		case 'shortcut':
			if (content.fileName && isLinksFileName(content.fileName)) {
				return { href: linksFileHref(content.id), external: false };
			}
			// 専用のページが無いファイル (画像・PDF・音声・動画) は、「非表示」などでも、入っているグループを開く。
			return { href: parentHref(content), external: false };
	}
}
