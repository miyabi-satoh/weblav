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

/** フォルダーを指すコンテンツの見せ方。サーバーは2つの真偽値で持ち、同時には真にならない (→ docs/folders.md「3つの見せ方」)。 */
export type FolderView = 'folder' | 'library' | 'html';

export function folderView(content: { listView?: boolean; htmlPages?: boolean }): FolderView {
	if (content.htmlPages) return 'html';
	return content.listView ? 'library' : 'folder';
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
export function contentTypeIcon(type: ContentType, view: FolderView = 'folder'): typeof FileIcon {
	// 地球儀はヘッダーの言語の切り替えが使っている。
	if (type === 'folder' && view === 'html') return AppWindowIcon;
	if (type === 'link') return LinkIcon;
	if (type === 'folder') return FolderIcon;
	if (type === 'group') return FolderTreeIcon;
	return FileIcon;
}
