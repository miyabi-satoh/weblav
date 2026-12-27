<script lang="ts">
	import { Spinner } from '#lib/components/ui/spinner/index.ts';
	import { highlightCode, highlightCodeBlock, isCodeFileName } from '#lib/code-highlight.ts';
	import { isPlainClick } from '#lib/image-viewer.ts';
	import type { ContentLocation } from '#lib/content-location.ts';
	import {
		isMarkdownFileName,
		LINKED_PATH_ATTRIBUTE,
		renderMarkdownPreview
	} from '#lib/markdown-preview.ts';
	import * as m from '#lib/paraglide/messages.js';

	// ビューアーのテキストの本文 (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
	let {
		src,
		fileName,
		source = false,
		location,
		onopenpath,
		onpreviewunavailable,
		onerror
	}: {
		src: string;
		fileName: string;
		/** Markdown のファイルを、組まずにソースのまま見せる。ほかのファイルには効かない。 */
		source?: boolean;
		/** このファイルの場所。Markdown のプレビューが、相対パスの画像とリンクを解決するのに使う。 */
		location?: ContentLocation;
		/** プレビューの相対パスのリンクが押された。`path` はコンテンツの登録先からの相対パス。 */
		onopenpath?: (path: string) => void;
		/** Markdown を組めず (大きすぎるなど)、ソースのまま見せることになった。 */
		onpreviewunavailable?: () => void;
		onerror: () => void;
	} = $props();

	/** これより大きいファイルはページに読み込まない。ログのような巨大なファイルで画面を固めないため。 */
	const MAX_BYTES = 2 * 1024 * 1024;

	let container: HTMLDivElement;
	/** キーで送る枠 (→ file-viewer.svelte)。 */
	export function scroller(): HTMLElement {
		return container;
	}

	let text = $state<string>();
	/** 色を付けた HTML。付けないファイルと、付け終わるまでは `undefined`。 */
	let highlighted = $state<string>();
	/** Markdown を組んで無害化した HTML。組み終わるまでは `undefined`、組まない・組めないときは `null`。 */
	let preview = $state<string | null>();

	let isCode = $derived(isCodeFileName(fileName));
	let isMarkdown = $derived(isMarkdownFileName(fileName));
	// 組めないときは、ソースのまま見せる。
	let showPreview = $derived(isMarkdown && !source && preview !== null);

	/**
	 * UTF-8 として読めなければ Shift_JIS で読む。Windows のメモ帳が古くから保存してきた日本語の
	 * テキストは Shift_JIS が多く、サーバーは文字コードを見ずに返すため。
	 */
	function decode(bytes: ArrayBuffer): string {
		try {
			return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
		} catch {
			return new TextDecoder('shift_jis').decode(bytes);
		}
	}

	$effect(() => {
		const url = src;
		const controller = new AbortController();
		text = undefined;
		highlighted = undefined;
		preview = undefined;
		void (async () => {
			try {
				const response = await fetch(url, { signal: controller.signal });
				const length = Number(response.headers.get('content-length'));
				if (!response.ok || length > MAX_BYTES) throw new Error();
				const bytes = await response.arrayBuffer();
				if (bytes.byteLength > MAX_BYTES) throw new Error();
				text = decode(bytes);
			} catch {
				if (!controller.signal.aborted) onerror();
			}
		})();
		return () => controller.abort();
	});

	// 組めなくても色を付けられなくても、素のテキストは読めているので案内は出さない。
	$effect(() => {
		if (text === undefined || !isMarkdown) return;
		let cancelled = false;
		renderMarkdownPreview(text, m.common_scroll_table_label(), location)
			.catch(() => undefined)
			.then((html) => {
				if (cancelled) return;
				preview = html ?? null;
				if (preview === null) onpreviewunavailable?.();
			});
		return () => (cancelled = true);
	});

	// Markdown のソースは、ソースを見せるときに初めて色を付ける。プレビューを待たせないため。
	$effect(() => {
		if (text === undefined || showPreview || highlighted !== undefined) return;
		let cancelled = false;
		highlightCode(fileName, text)
			.catch(() => undefined)
			.then((html) => {
				if (!cancelled) highlighted = html;
			});
		return () => (cancelled = true);
	});

	/** 相対パスのリンクは、ページを移らずにビューアーで開く。修飾キー付きは、ブラウザーの別のタブで開く動きに任せる。 */
	function handlePreviewClick(event: MouseEvent) {
		if (!isPlainClick(event)) return;
		if (!(event.target instanceof Element)) return;
		const path = event.target
			.closest(`a[${LINKED_PATH_ATTRIBUTE}]`)
			?.getAttribute(LINKED_PATH_ATTRIBUTE);
		if (!path) return;
		event.preventDefault();
		onopenpath?.(path);
	}

	/** 読めなかった画像は、代わりの文字にする。相対パスの先がアイテムでない・無いときに、壊れた画像の印を出さないため。 */
	function replaceBrokenImages(article: HTMLElement) {
		for (const image of article.querySelectorAll('img')) {
			// 組み直しで外れた画像は置き換えない (decode は後から返る)。
			const replace = () => {
				if (image.isConnected) image.replaceWith(document.createTextNode(image.alt));
			};
			// 読み終えて幅が 0 でも、寸法を持たない SVG は読めている。読めなかったかは decode で確かめる。
			if (image.complete && image.naturalWidth === 0) image.decode().catch(replace);
			else image.addEventListener('error', replace, { once: true });
		}
	}

	/** プレビューの中のコードの塊に、言語の指定 (```` ```yaml ````) に合わせて色を付ける。 */
	function highlightCodeBlocks(article: HTMLElement) {
		// 無害化で、コードの塊の class は `language-<言語>` の1つだけになっている (→ #lib/markdown-preview.ts)。
		for (const code of article.querySelectorAll<HTMLElement>('pre > code[class^="language-"]')) {
			const language = code.className.slice('language-'.length);
			void highlightCodeBlock(language, code.textContent)
				.catch(() => undefined)
				.then((html) => {
					// highlight.js が中身をエスケープして返す (→ #lib/code-highlight.ts)。
					if (html !== undefined && code.isConnected) code.innerHTML = html;
				});
		}
	}
</script>

<div class="size-full overflow-auto p-4" bind:this={container}>
	{#if text === undefined || (showPreview && preview === undefined)}
		<div class="flex size-full items-center justify-center">
			<Spinner class="size-8 text-white" aria-label={m.common_loading()} />
		</div>
	{:else if showPreview}
		<!-- 無害化した HTML (→ #lib/markdown-preview.ts)。 -->
		<!-- eslint-disable svelte/no-at-html-tags -->
		{#key preview}
			<!-- FIX: 本文の板と、下のソースの板は overflow-auto にする。WebKit (Safari・Mac のウィンドウ) は、段落の間や行末の選択を一番近い選択の根の端まで塗り、overflow が visible の箱は根にならないため。外の div まで塗られ、板の外が窓の端まで選択の色になる。 -->
			<!-- 押されるのは中の相対パスのリンクで、この要素はそのクリックを受けるだけ。リンクは Enter でもクリックを起こすので、キーの操作は別に要らない。 -->
			<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
			<article
				class="markdown-body markdown-preview code-view mx-auto max-w-4xl overflow-auto rounded-md bg-background p-4 text-base leading-relaxed break-words text-foreground sm:p-6"
				{@attach highlightCodeBlocks}
				{@attach replaceBrokenImages}
				onclick={handlePreviewClick}
			>
				{@html preview}
			</article>
		{/key}
		<!-- eslint-enable svelte/no-at-html-tags -->
	{:else}
		<!-- highlight.js が中身をエスケープして返すので、{@html} に渡してよい (→ #lib/code-highlight.ts)。 -->
		<!-- eslint-disable svelte/no-at-html-tags -->
		<pre
			class={[
				'mx-auto max-w-4xl overflow-auto rounded-md bg-background p-4 break-words whitespace-pre-wrap text-foreground sm:p-6',
				isCode
					? 'code-view font-mono text-sm leading-6'
					: 'font-sans text-sm leading-6 sm:text-base'
			]}
		>{#if highlighted !== undefined}{@html highlighted}{:else}{text}{/if}</pre>
		<!-- eslint-enable svelte/no-at-html-tags -->
	{/if}
</div>

<style>
	/* ソースの色 (→ docs/ui.md「PDF・動画・テキストのビューアー」)。 */
	.code-view {
		--code-keyword: #cf222e;
		--code-title: #8250df;
		--code-constant: #0550ae;
		--code-string: #0a3069;
		--code-built-in: #953800;
		--code-comment: #6e7781;
		--code-tag: #116329;
		--code-addition-bg: #dafbe1;
		--code-deletion: #82071e;
		--code-deletion-bg: #ffebe9;
	}
	:global(.dark) .code-view {
		--code-keyword: #ff7b72;
		--code-title: #d2a8ff;
		--code-constant: #79c0ff;
		--code-string: #a5d6ff;
		--code-built-in: #ffa657;
		--code-comment: #8b949e;
		--code-tag: #7ee787;
		--code-addition-bg: #033a16;
		--code-deletion: #ffdcd7;
		--code-deletion-bg: #67060c;
	}
	.code-view
		:global(
			:is(
				.hljs-doctag,
				.hljs-keyword,
				.hljs-template-tag,
				.hljs-template-variable,
				.hljs-type,
				.hljs-variable.language_
			)
		) {
		color: var(--code-keyword);
	}
	.code-view :global(:is(.hljs-title, .hljs-title.class_, .hljs-title.function_)) {
		color: var(--code-title);
	}
	.code-view
		:global(
			:is(
				.hljs-attr,
				.hljs-attribute,
				.hljs-literal,
				.hljs-meta,
				.hljs-number,
				.hljs-operator,
				.hljs-variable,
				.hljs-selector-attr,
				.hljs-selector-class,
				.hljs-selector-id,
				.hljs-section
			)
		) {
		color: var(--code-constant);
	}
	.code-view :global(:is(.hljs-regexp, .hljs-string, .hljs-meta .hljs-string)) {
		color: var(--code-string);
	}
	.code-view :global(:is(.hljs-built_in, .hljs-symbol, .hljs-bullet)) {
		color: var(--code-built-in);
	}
	.code-view :global(:is(.hljs-comment, .hljs-code, .hljs-formula)) {
		color: var(--code-comment);
	}
	.code-view :global(:is(.hljs-name, .hljs-quote, .hljs-selector-tag, .hljs-selector-pseudo)) {
		color: var(--code-tag);
	}
	.code-view :global(:is(.hljs-section, .hljs-strong)) {
		font-weight: bold;
	}
	.code-view :global(.hljs-emphasis) {
		font-style: italic;
	}
	.code-view :global(.hljs-addition) {
		color: var(--code-tag);
		background-color: var(--code-addition-bg);
	}
	.code-view :global(.hljs-deletion) {
		color: var(--code-deletion);
		background-color: var(--code-deletion-bg);
	}

	/* Markdown のプレビュー。マニュアルと共通の組み方 (layout.css の markdown-body) との違いだけを書く。
	   引用は、マニュアルのような注意の囲みではなく、ふつうの引用として左に線を引く。 */
	.markdown-preview :global(> :first-child) {
		margin-top: 0;
	}
	.markdown-preview :global(> :last-child) {
		margin-bottom: 0;
	}
	.markdown-preview :global(:is(h4, h5, h6)) {
		margin: 1.25rem 0 0.5rem;
		font-weight: 700;
	}
	.markdown-preview :global(blockquote) {
		margin: 0.75rem 0;
		padding-left: 1rem;
		border-left: 4px solid var(--border);
		color: var(--muted-foreground);
	}
	.markdown-preview :global(img) {
		max-width: 100%;
		height: auto;
	}
	.markdown-preview :global(hr) {
		margin: 1.5rem 0;
		border-top: 1px solid var(--border);
	}
	.markdown-preview :global(code) {
		font-size: 0.875em;
	}
	/* コードの塊の地は本文と同じにし、枠で囲む。地の色を変えると、ソースの色のコントラストが下がるため。 */
	.markdown-preview :global(pre) {
		line-height: 1.5rem;
	}
	/* 表の中のコードの塊 (フロントマターの入れ子の値) は、枠を重ねず、折り返す。折り返さないと、表ごと広がってほかの値が見切れるため。 */
	.markdown-preview :global(:is(th, td) pre) {
		margin: 0;
		padding: 0;
		border: 0;
		white-space: pre-wrap;
	}
</style>
