/**
 * コンテンツの種類ごとの扱いの違い。表示ラベルは `content-labels.ts`。
 */
import AppWindowIcon from '@lucide/svelte/icons/app-window';
import FileIcon from '@lucide/svelte/icons/file';
import FolderIcon from '@lucide/svelte/icons/folder';
import FolderTreeIcon from '@lucide/svelte/icons/folder-tree';
import LinkIcon from '@lucide/svelte/icons/link';
import type { components } from '#lib/api/schema.js';

type ContentType = components['schemas']['ContentType'];

/**
 * 画面で種類として見せるもの。Web サイトは、フォルダーを指すコンテンツの見方の1つ (`webSite`) で、
 * サーバーの種類は `folder` だが、開き方がほかと違うので、一覧と追加の窓では別の種類として見せる。
 */
export type ContentKind = ContentType | 'webSite';

export function contentKind(content: { type: ContentType; webSite?: boolean }): ContentKind {
	return content.type === 'folder' && content.webSite ? 'webSite' : content.type;
}

/**
 * サーバー上のディレクトリを登録する種類 (`folder`) か。
 *
 * この種類だけがパスを持ち、登録には「共有」が要る (→ docs/folders.md「共有」)。
 */
export function isDirectoryContentType(type: ContentType): boolean {
	return type === 'folder';
}

/** 共有の中の場所を指す種類か。場所を選ぶ欄を持つ。ファイルを指すもの (`shortcut`) は、数える確認とパターンを持たない。 */
export function isPathContentType(type: ContentType): boolean {
	return type === 'folder' || type === 'shortcut';
}

/** 種類を表すアイコン。大きさや色は呼び出し側で決める。 */
export function contentTypeIcon(type: ContentKind): typeof FileIcon {
	// 地球儀はヘッダーの言語の切り替えが使っている。
	if (type === 'webSite') return AppWindowIcon;
	if (type === 'link') return LinkIcon;
	if (type === 'folder') return FolderIcon;
	if (type === 'group') return FolderTreeIcon;
	return FileIcon;
}
