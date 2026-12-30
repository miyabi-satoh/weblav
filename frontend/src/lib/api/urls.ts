/**
 * API エンドポイントへの直リンクを組み立てる。
 *
 * SvelteKit のルートではないため `resolve()` は通さない。`resolve()` は route id を
 * 解決するもので、`/api/v1/...` は対象外。
 *
 * このリンクを置く `<a>` には `rel="external"` を付ける。付けないと SPA ルーターが
 * アプリ内の遷移として横取りする。
 */

import { pathQuery, withQuery } from '#lib/href.ts';
import type { LinksFileTarget } from '#lib/links-file.ts';

/**
 * `GET /api/v1/contents/{id}/download` へのリンク。
 *
 * `path` は folder コンテンツ配下の相対パス。ショートカットでは省く。
 */
export function contentDownloadHref(contentId: number, path?: string): string {
	const base = `/api/v1/contents/${contentId}/download`;
	return withQuery(base, pathQuery(path));
}

/**
 * `GET /api/v1/admin/logs` へのリンク。サーバーのログを、古い日から順につなげたテキストの添付で返す。
 * `download` 属性を付けた `<a>` は SPA ルーターが横取りしないので、`rel="external"` は要らない。
 */
export function adminLogsHref(): string {
	return '/api/v1/admin/logs';
}

/**
 * `GET /api/v1/admin/backup` へのリンク。作りながら返す zip。ファイル名は画面が `download` 属性で付ける。
 * `ticket` は `POST /api/v1/admin/backup/ticket` で受け取った、一度だけ使える引換券。
 */
export function adminBackupHref(ticket: string): string {
	return withQuery('/api/v1/admin/backup', { ticket });
}

/** `GET /api/v1/contents/{id}/remote` へのリンク。`link` コンテンツの URL のファイルを、サーバーが取ってきて流す。 */
export function contentRemoteHref(contentId: number): string {
	return `/api/v1/contents/${contentId}/remote`;
}

/** どの一覧のファイルかを指すクエリ。API と画面 (`/links/[id]`) で同じ形にする。 */
export function linksFileQuery(target: LinksFileTarget): Record<string, string> {
	return {
		...pathQuery(target.path),
		...(target.item === undefined ? {} : { item: String(target.item) })
	};
}

/**
 * `GET /api/v1/contents/{id}/links/remote` へのリンク。リンクの一覧のファイルの中のリンクの URL のファイルを、
 * サーバーが取ってきて流す。一覧の指し方は `GET /contents/{id}/links` と同じ。
 */
export function linksFileRemoteHref(
	contentId: number,
	target: LinksFileTarget,
	url: string
): string {
	return withQuery(`/api/v1/contents/${contentId}/links/remote`, {
		...linksFileQuery(target),
		url
	});
}

/** `GET /api/v1/contents/{id}/thumbnail` へのリンク。`path` は `contentDownloadHref` と同じ。 */
export function contentThumbnailHref(contentId: number, path?: string): string {
	const base = `/api/v1/contents/${contentId}/thumbnail`;
	return withQuery(base, pathQuery(path));
}

/** `GET /api/v1/shares/{id}/download` へのリンク。`path` は共有の一番上からの相対パス。 */
export function shareDownloadHref(shareId: number, path: string): string {
	return withQuery(`/api/v1/shares/${shareId}/download`, { path });
}

/**
 * `GET /api/v1/shares/{id}/zip` へのリンク。選んだものを作りながら返す zip。ファイル名はサーバーが付ける。
 * `ticket` は `POST` の同じ口で、選んだものを渡して受け取った引換券。
 */
export function shareZipHref(shareId: number, ticket: string): string {
	return withQuery(`/api/v1/shares/${shareId}/zip`, { ticket });
}

/** `GET /api/v1/shares/{id}/thumbnail` へのリンク。`path` は `shareDownloadHref` と同じ。 */
export function shareThumbnailHref(shareId: number, path: string): string {
	return withQuery(`/api/v1/shares/${shareId}/thumbnail`, { path });
}

/** `GET /api/v1/contents/{id}/items/{item_id}/download` へのリンク。 */
export function archiveItemDownloadHref(contentId: number, itemId: number): string {
	return `/api/v1/contents/${contentId}/items/${itemId}/download`;
}

/** `GET /api/v1/contents/{id}/archive/download` へのリンク。`path` (登録先からの相対パス) でアイテムを指す。 */
export function archiveFileHref(contentId: number, path: string): string {
	return withQuery(`/api/v1/contents/${contentId}/archive/download`, { path });
}

/** `GET /api/v1/contents/{id}/items/{item_id}/manage-download` へのリンク。編集ページ用。 */
export function archiveItemManageDownloadHref(contentId: number, itemId: number): string {
	return `/api/v1/contents/${contentId}/items/${itemId}/manage-download`;
}

/** `GET /api/v1/contents/{id}/items/{item_id}/manage-thumbnail` へのリンク。編集ページ用。 */
export function archiveItemManageThumbnailHref(contentId: number, itemId: number): string {
	return `/api/v1/contents/${contentId}/items/${itemId}/manage-thumbnail`;
}

/** `GET /api/v1/contents/{id}/archive/manage-download` へのリンク。編集ページ用。 */
export function archiveManageFileHref(contentId: number, path: string): string {
	return withQuery(`/api/v1/contents/${contentId}/archive/manage-download`, { path });
}

/** `GET /api/v1/contents/{id}/items/{item_id}/thumbnail` へのリンク。 */
export function archiveItemThumbnailHref(contentId: number, itemId: number): string {
	return `/api/v1/contents/${contentId}/items/${itemId}/thumbnail`;
}

/** `GET /api/v1/help/images/{name}` へのリンク。マニュアルの本文と同じ言語 (`locale`) の画像を取る。 */
export function helpImageHref(name: string, locale: string): string {
	return withQuery(`/api/v1/help/images/${name}`, { locale });
}

/** フォルダーを HTML ページとして開く入口。サーバーが、期限つきのアドレスへ転送する (→ `src/api/html_pages.rs`)。`path` は中のファイル。 */
export function htmlPagesHref(id: number, path = ''): string {
	return `/html/${id}/${path.split('/').map(encodeURIComponent).join('/')}`;
}
