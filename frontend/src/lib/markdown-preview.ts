/**
 * テキストのビューアーで、Markdown のファイルを組んで見せる (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
 * marked と DOMPurify は、プレビューを開いたときに読み込む。
 */

import { MARKDOWN_EXTENSIONS, MAX_FORMATTED_LENGTH } from '#lib/code-highlight.ts';
import { resolveRelativePath, type ContentLocation } from '#lib/content-location.ts';
import { fileExtension } from '#lib/file-kind.ts';
import { renderFrontMatterTable, splitFrontMatter } from '#lib/front-matter.ts';
import { escapeHtml } from '#lib/html.ts';

/** Markdown として組んで見せるファイルか。 */
export function isMarkdownFileName(fileName: string): boolean {
	const extension = fileExtension(fileName);
	return extension !== undefined && MARKDOWN_EXTENSIONS.includes(extension);
}

/**
 * 残す要素と属性。Markdown が出す形だけを許し、ほかは中身の文字だけを残す。
 * DOMPurify の既定は `<style>`・`<form>`・`style` 属性なども通し、アプリの画面を覆ったり書き換えたりできるため。
 * `input` は、marked がタスクリスト (`- [ ]`) に出すチェックボックス。
 */
const ALLOWED_TAGS = [
	'a',
	'blockquote',
	'br',
	'code',
	'del',
	'details',
	'div',
	'em',
	'h1',
	'h2',
	'h3',
	'h4',
	'h5',
	'h6',
	'hr',
	'img',
	'input',
	'kbd',
	'li',
	'ol',
	'p',
	'pre',
	's',
	'span',
	'strong',
	'sub',
	'summary',
	'sup',
	'table',
	'tbody',
	'td',
	'th',
	'thead',
	'tr',
	'ul'
];
const ALLOWED_ATTR = [
	'align',
	'alt',
	'aria-label',
	'checked',
	'class',
	'colspan',
	'disabled',
	'href',
	'open',
	'role',
	'rowspan',
	'src',
	'start',
	'tabindex',
	'title',
	'type'
];

/** リンク先として残す URL。相対パスはファイルの場所から解決し、ほかの形 (`javascript:` など) はリンクを外して文字だけ残す。 */
const LINK_URL = /^(https?:|mailto:)/i;
/** 画像として読み込む URL。 */
const IMAGE_URL = /^https?:/i;
/** 残す `class`。アプリの画面の class (Tailwind) を書かれると、画面を覆う形にもできるため絞る。 */
const ALLOWED_CLASS = /^(language-\S+|table-scroll)$/;
/** 相対パスのリンクに付ける、解決した登録先からの相対パス。押したときに、ビューアーでそのファイルを開く。 */
export const LINKED_PATH_ATTRIBUTE = 'data-linked-path';

/**
 * `text` を、無害化した HTML にする。組まないもの (長すぎる・無害化できない) は `undefined`。
 *
 * @param tableLabel 表を包む領域の名前 (→ #lib/manual-markdown.ts の `ScrollTableRenderer`)。
 * @param location このファイルの場所。無ければ、相対パスの画像とリンクを解決しない (ファイル1つのコンテンツなど)。
 */
export async function renderMarkdownPreview(
	text: string,
	tableLabel: string,
	location?: ContentLocation
): Promise<string | undefined> {
	if (text.length > MAX_FORMATTED_LENGTH) return undefined;
	const [
		{ marked },
		{ ScrollTableRenderer, collapseCjkLineBreaks, wrapScrollTable },
		{ default: DOMPurify }
	] = await Promise.all([import('marked'), import('#lib/manual-markdown.ts'), import('dompurify')]);
	const frontMatter = splitFrontMatter(text);
	let html = collapseCjkLineBreaks(
		marked.parse(frontMatter?.body ?? text, {
			async: false,
			renderer: new ScrollTableRenderer(tableLabel)
		})
	);
	if (frontMatter) {
		const table = await renderFrontMatterTable(frontMatter.yaml);
		html =
			(table === undefined
				? `<pre><code class="language-yaml">${escapeHtml(frontMatter.yaml)}</code></pre>`
				: wrapScrollTable(table, tableLabel)) + html;
	}
	const fragment = DOMPurify.sanitize(html, {
		ALLOWED_TAGS,
		ALLOWED_ATTR,
		// 既定では `data-*` を残す。書かれた `data-linked-path` で、見えている URL と別のファイルを開かせないため外す。
		ALLOW_DATA_ATTR: false,
		RETURN_DOM_FRAGMENT: true
	});
	// FIX: DOMPurify は入力から文書を組めないとき null を返す (3.5.1 で型に出た)。
	// 無害化できなかった中身は出さず、組めないものとして素のテキストに戻す。
	if (fragment === null) return undefined;
	for (const element of fragment.querySelectorAll('[class]')) {
		if (!ALLOWED_CLASS.test(element.getAttribute('class') ?? '')) element.removeAttribute('class');
	}
	for (const input of fragment.querySelectorAll('input')) {
		if (input.getAttribute('type') === 'checkbox') input.setAttribute('disabled', '');
		else input.remove();
	}
	// 相対パスは、そのままではこのページの URL から解決されて別のものを指すので、ファイルの場所から解決し直す。
	const resolve = (href: string | null) => {
		if (href === null || location === undefined) return undefined;
		const path = resolveRelativePath(location.path, href);
		return path === undefined ? undefined : { path, src: location.src(path) };
	};
	for (const link of fragment.querySelectorAll('a')) {
		const href = link.getAttribute('href');
		const linked = resolve(href);
		if (linked) {
			// href は、別のタブで開く操作 (中クリックなど) のために残す。
			link.setAttribute('href', linked.src);
			link.setAttribute(LINKED_PATH_ATTRIBUTE, linked.path);
		} else if (href === null || !LINK_URL.test(href)) {
			link.removeAttribute('href');
		} else {
			// ビューアーの下の一覧を残したまま、別のタブで開く。
			link.setAttribute('target', '_blank');
			link.setAttribute('rel', 'noopener noreferrer');
		}
	}
	for (const image of fragment.querySelectorAll('img')) {
		const src = image.getAttribute('src');
		const resolved = resolve(src);
		if (resolved) {
			image.setAttribute('src', resolved.src);
		} else if (src === null || !IMAGE_URL.test(src)) {
			image.replaceWith(document.createTextNode(image.getAttribute('alt') ?? ''));
		}
	}
	const container = document.createElement('div');
	container.append(fragment);
	return container.innerHTML;
}
