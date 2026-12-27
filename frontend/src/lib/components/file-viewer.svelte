<script lang="ts">
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import { isWindowSession } from '#lib/window-session.ts';
	import { Dialog as DialogPrimitive } from 'bits-ui';
	import { beforeNavigate } from '$app/navigation';
	import { page } from '$app/state';
	import ChevronLeftIcon from '@lucide/svelte/icons/chevron-left';
	import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
	import DownloadIcon from '@lucide/svelte/icons/download';
	import FitIcon from '@lucide/svelte/icons/move-horizontal';
	import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
	import XIcon from '@lucide/svelte/icons/x';
	import ZoomInIcon from '@lucide/svelte/icons/zoom-in';
	import ZoomOutIcon from '@lucide/svelte/icons/zoom-out';
	import { fileViewer } from '#lib/file-viewer.svelte.ts';
	import { isMarkdownFileName } from '#lib/markdown-preview.ts';
	import { nowPlaying } from '#lib/now-playing.svelte.ts';
	import OfficeView from '#lib/components/office-view.svelte';
	import PdfView from '#lib/components/pdf-view.svelte';
	import TextView from '#lib/components/text-view.svelte';
	import { Spinner } from '#lib/components/ui/spinner/index.ts';
	import VideoPlayer from '#lib/components/video-player.svelte';
	import { viewerButtonClass } from '#lib/viewer-button.ts';
	import { hasMouse, viewerBars } from '#lib/viewer-bars.svelte.ts';
	import { viewerSwipe } from '#lib/viewer-swipe.ts';
	import { verticalScrollDelta } from '#lib/viewer-scroll.ts';
	import {
		KEY_PAN_STEP,
		MAX_ZOOM,
		nextZoomStep,
		ZOOM_EPSILON,
		ZOOM_STEPS
	} from '#lib/viewer-zoom.ts';
	import { followPreviewUrl, previewClosed, previewLeaving } from '#lib/preview-url.svelte.ts';
	import { closeViewers, openLinkedPath, openViewerAt } from '#lib/viewer-items.ts';
	import * as m from '#lib/paraglide/messages.js';

	// PDF・動画・テキストなどをページの上に重ねて表示するビューアー (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
	// 画面に1つだけ置き (→ routes/+layout.svelte)、一覧の行は `#lib/viewer-items.ts` を通して開く。

	let zoom = $state<number | null>(null);
	let scale = $state(1);
	let fitScale = $state(1);
	let pdfView = $state<ReturnType<typeof PdfView>>();
	let textView = $state<ReturnType<typeof TextView>>();
	let content = $state<HTMLElement | null>(null);
	function changeZoom(direction: 1 | -1) {
		zoom = nextZoomStep(scale, direction);
	}
	/**
	 * 前後の矢印を出すか。タッチの端末ではスワイプで移るので、マウスがあると分かるまで出さない
	 * (画像のビューアーの PhotoSwipe と同じ。→ docs/ui.md「ビューアーの操作」)。
	 */
	let showArrows = $state(hasMouse());
	let failed = $state(false);
	/** Markdown をソースのまま見せる。開いたときはプレビュー (GitHub のファイルの表示と同じ)。 */
	let markdownSource = $state(false);
	/** 大きすぎるなどで組めず、ソースで見せている (→ docs/ui.md「PDF・動画・テキストのビューアー」)。 */
	let previewUnavailable = $state(false);
	// 切り替えの選んでいる側を、見せているものに合わせる。組めないのに「プレビュー」を選んだままにしない。
	let showingSource = $derived(markdownSource || previewUnavailable);

	let current = $derived(fileViewer.current);
	// 新しいタブで開く先。API への直リンクか、URL のファイルの元の URL (→ #lib/api/urls.ts)。
	let openHref = $derived(current?.originalUrl ?? current?.src);
	// Mac のアプリウィンドウには印刷や保存のメニューが無く、新しいタブの代わりに開く2つ目のウィンドウでも
	// できないので、保存のボタンを出す。保存したファイルをほかのアプリで開いて印刷する。
	// 動画サイトの埋め込みは WebLAV の外のページなので出さない (押すとウィンドウがそのページへ移る)。
	let windowSession = $derived(isWindowSession(page.data.user));

	// 戻るなどで画面を移ったら閉じる。移った先の上に、前の画面のファイルを残さない。
	// 開いているものを URL に写す shallow routing の履歴 (→ #lib/preview-url.svelte.ts) は、画面の移動にならないので、ここは通らない。
	beforeNavigate((navigation) => {
		if (previewLeaving(navigation)) closeViewers();
	});

	// 画像のビューアーの分もここで受ける。ページをまたいで1つだけ置く部品は、これだけのため (→ routes/+layout.svelte)。
	followPreviewUrl({ open: openViewerAt, close: closeViewers });

	/** 閉じるボタン・Esc で閉じた。開いているものを URL から外す。 */
	function setOpen(value: boolean) {
		fileViewer.open = value;
		if (!value) previewClosed();
	}

	// 別のファイルに移ったら、倍率と読めなかった印を戻す。
	$effect.pre(() => {
		void current?.src;
		zoom = null;
		scale = 1;
		fitScale = 1;
		failed = false;
		markdownSource = false;
		previewUnavailable = false;
		// バーをタップで隠せるのは PDF だけ。ほかの種類ではバーを出し、その後の PDF・画像でも隠したままにしない。
		// 隠したまま移ると、バーを見た後に開いた PDF で、なぜ隠れているのか分からないため。
		if (current && current.kind !== 'pdf') viewerBars.hidden = false;
	});

	function handleKeydown(event: KeyboardEvent) {
		if (!fileViewer.open || event.defaultPrevented) return;
		// 文字を打つ部品と、ビューアーの外 (上に重ねた別のダイアログなど) で押したキーは受けない。
		// フォーカスが外れて body・html にあるときは受ける (→ 下の `<svelte:document>`)。
		if (
			event.target instanceof Element &&
			(event.target.closest(
				'input, textarea, select, [contenteditable]:not([contenteditable="false"])'
			) ||
				(event.target !== document.body &&
					event.target !== document.documentElement &&
					!content?.contains(event.target)))
		)
			return;
		// z で拡大と幅に合わせた大きさを切り替える (画像のビューアーの PhotoSwipe と同じ。→ docs/ui.md「ビューアーの操作」)。
		if (
			current?.kind === 'pdf' &&
			event.key === 'z' &&
			!event.altKey &&
			!event.ctrlKey &&
			!event.metaKey &&
			!event.shiftKey
		) {
			pdfView?.toggleZoom();
			event.preventDefault();
			return;
		}
		// テキストと PDF は、上下キー・スペース・Page Up / Down・Home / End で縦に送る。拡大した PDF は、左右キーでも表示を動かす
		// (画像のビューアーと同じ)。
		const box = failed ? undefined : (pdfView ?? textView)?.scroller();
		if (box) {
			const top = verticalScrollDelta(event, box);
			const left =
				top === null &&
				current?.kind === 'pdf' &&
				scale > fitScale + ZOOM_EPSILON &&
				!event.altKey &&
				!event.ctrlKey &&
				!event.metaKey
					? event.key === 'ArrowLeft'
						? -KEY_PAN_STEP
						: event.key === 'ArrowRight'
							? KEY_PAN_STEP
							: 0
					: 0;
			if (top !== null || left !== 0) {
				box.scrollBy({ top: top ?? 0, left });
				event.preventDefault();
				return;
			}
		}
		// Markdown のプレビューの表は、フォーカスを当てて左右キーで横に送る (→ #lib/manual-markdown.ts)。
		if (event.target instanceof Element && event.target.closest('.table-scroll')) return;
		// Excel の表 (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
		if (event.target instanceof Element && event.target.closest('[data-office-view]')) return;
		if (event.key === 'ArrowLeft') fileViewer.previous();
		else if (event.key === 'ArrowRight') fileViewer.next();
		else return;
		event.preventDefault();
	}
</script>

<!-- ADR: キーはダイアログでなく document で受ける (画像のビューアーの PhotoSwipe と同じ)。押したボタンが無効になる
     (「幅に合わせる」・端の「次のファイル」) と、フォーカスがダイアログの外へ外れ、ダイアログに付けたのでは受けられないため。 -->
<svelte:document onkeydown={handleKeydown} />

<DialogPrimitive.Root bind:open={() => fileViewer.open, setOpen}>
	<DialogPrimitive.Portal>
		<DialogPrimitive.Content
			bind:ref={content}
			class="fixed inset-0 z-50 flex flex-col bg-black text-white outline-none"
			onOpenAutoFocus={(event) => {
				// 初めのボタン (PDF では縮小) に置くと、スペースで送るつもりで押してしまうため、ビューアーそのものに置く。
				event.preventDefault();
				content?.focus({ preventScroll: true });
			}}
			onpointerdown={(event) => {
				if (event.pointerType === 'mouse') showArrows = true;
			}}
		>
			{#if current}
				<!-- PDF では帯を PDF に重ね、タップで隠せるようにする (写真・Acrobat と同じ)。隠しても PDF の位置が動かないため。 -->
				<div
					class={[
						'flex min-h-13 shrink-0 flex-wrap items-center gap-x-1 px-1 md:min-h-14 md:px-2',
						current.kind === 'pdf' &&
							!failed &&
							'absolute inset-x-0 top-0 z-10 bg-black/80 transition-opacity',
						current.kind === 'pdf' && !failed && viewerBars.hidden && 'invisible opacity-0'
					]}
				>
					{#if fileViewer.count > 1}
						<span class="shrink-0 px-2 text-sm text-white/80">
							{fileViewer.index + 1} / {fileViewer.count}
						</span>
					{/if}
					<DialogPrimitive.Title class="min-w-0 flex-1 truncate px-2 text-sm">
						{current.title}
					</DialogPrimitive.Title>
					{#if fileViewer.leaving}
						<!-- 隣の画像を読み終えるまで待つ間 (→ docs/ui.md「画像のプレビュー」)。 -->
						<Spinner class="mx-2 size-5 text-white/80" aria-label={m.common_loading()} />
					{/if}
					{#if current.kind === 'pdf' && !failed}
						<!-- ADR: スマートフォンの幅では、拡大・縮小の操作を出さずピンチとダブルタップに任せる (画像のビューアーも同じ)。
						     タッチ向けのビューアーはどれもボタンと倍率を持たず、Chrome の PDF ビューアーも狭い幅では消すため。
						     ファイル名の幅も空く。 -->
						<WithTooltip onDark label={m.viewer_zoom_out_button()}>
							{#snippet child({ props })}
								<button
									{...props}
									type="button"
									class={[viewerButtonClass, 'max-sm:hidden']}
									disabled={scale <= ZOOM_STEPS[0]}
									onclick={() => changeZoom(-1)}
								>
									<ZoomOutIcon class="size-5" />
									<span class="sr-only">{m.viewer_zoom_out_button()}</span>
								</button>
							{/snippet}
						</WithTooltip>
						<!-- 倍率が変わったら読み上げる (`<output>` は role="status")。 -->
						<output
							aria-label={m.viewer_zoom_label()}
							class="px-1 text-sm tabular-nums max-sm:hidden"
						>
							{Math.round(scale * 100)}%
						</output>
						<WithTooltip onDark label={m.viewer_zoom_in_button()}>
							{#snippet child({ props })}
								<button
									{...props}
									type="button"
									class={[viewerButtonClass, 'max-sm:hidden']}
									disabled={scale >= MAX_ZOOM}
									onclick={() => changeZoom(1)}
								>
									<ZoomInIcon class="size-5" />
									<span class="sr-only">{m.viewer_zoom_in_button()}</span>
								</button>
							{/snippet}
						</WithTooltip>
						<WithTooltip onDark label={m.file_viewer_fit_width()}>
							{#snippet child({ props })}
								<button
									{...props}
									type="button"
									class={[viewerButtonClass, 'max-sm:hidden']}
									disabled={zoom === null}
									onclick={() => (zoom = null)}
								>
									<FitIcon class="size-5" />
									<span class="sr-only">{m.file_viewer_fit_width()}</span>
								</button>
							{/snippet}
						</WithTooltip>
					{/if}
					{#if current.kind === 'text' && isMarkdownFileName(current.fileName) && !failed}
						<!-- GitHub のファイルの表示の「Preview / Code」に倣い、選んでいる側を塗る。
						     スマートフォンの幅では、題名を押し縮めないようバーの2段目に回す。
						     ADR: ToggleGroup を使わない。ToggleGroup は左右キーで項目の間を移り、
						     開いた直後にフォーカスが乗るので、左右キーでファイルを送れなくなる。 -->
						<div class="order-last basis-full px-1 pb-2 sm:order-none sm:basis-auto sm:p-0">
							<div
								role="group"
								aria-label={m.file_viewer_markdown_view()}
								class="inline-flex rounded-md bg-white/10 p-0.5"
							>
								{#each [false, true] as source (source)}
									<button
										type="button"
										class={[
											'h-10 rounded px-2.5 text-sm transition-colors',
											showingSource === source
												? 'bg-white/20 text-white'
												: 'text-white/80 hover:text-white disabled:text-white/40'
										]}
										aria-pressed={showingSource === source}
										disabled={!source && previewUnavailable}
										onclick={() => (markdownSource = source)}
									>
										{source ? m.common_source() : m.file_viewer_markdown_preview()}
									</button>
								{/each}
							</div>
						</div>
					{/if}
					{#if windowSession && current.kind !== 'embed'}
						<!-- API への直リンク (→ #lib/api/urls.ts)。`download` 属性の付いたリンクは SPA ルーターが横取りしない。 -->
						<WithTooltip onDark label={m.action_download()}>
							{#snippet child({ props })}
								<!-- eslint-disable svelte/no-navigation-without-resolve -->
								<a
									{...props}
									href={current.src}
									download={current.fileName}
									class={viewerButtonClass}
								>
									<DownloadIcon class="size-5" />
									<span class="sr-only">{m.action_download()}</span>
								</a>
								<!-- eslint-enable svelte/no-navigation-without-resolve -->
							{/snippet}
						</WithTooltip>
					{/if}
					<WithTooltip onDark label={m.action_open_in_new_tab()}>
						{#snippet child({ props })}
							<a
								{...props}
								href={openHref}
								class={viewerButtonClass}
								target="_blank"
								rel="external noopener noreferrer"
							>
								<ExternalLinkIcon class="size-5" />
								<span class="sr-only">{m.action_open_in_new_tab()}</span>
							</a>
						{/snippet}
					</WithTooltip>
					<WithTooltip onDark label={m.action_close()}>
						{#snippet child({ props })}
							<DialogPrimitive.Close {...props} class={viewerButtonClass}>
								<XIcon class="size-5" />
								<span class="sr-only">{m.action_close()}</span>
							</DialogPrimitive.Close>
						{/snippet}
					</WithTooltip>
				</div>

				<div class="relative min-h-0 flex-1">
					<!-- 指で左右に払って前後へ移る (→ #lib/viewer-swipe.ts)。中身ごと指に付いて動かす。 -->
					<div
						class="absolute inset-0"
						{@attach viewerSwipe({
							canMove: (direction) =>
								!fileViewer.leaving &&
								fileViewer.index + direction >= 0 &&
								fileViewer.index + direction < fileViewer.count,
							move: (direction) => (direction === 1 ? fileViewer.next() : fileViewer.previous())
						})}
					>
						{#key current.src}
							{#if failed}
								<div
									class="flex size-full flex-col items-center justify-center gap-4 p-4 text-center"
								>
									<p>{m.file_viewer_error()}</p>
									<a
										href={openHref}
										class="text-white underline underline-offset-4"
										target="_blank"
										rel="external noopener noreferrer"
									>
										{m.action_open_in_new_tab()}
									</a>
								</div>
							{:else if current.kind === 'pdf'}
								<PdfView
									bind:this={pdfView}
									src={current.src}
									{zoom}
									onscale={(value, fit) => {
										scale = value;
										fitScale = fit;
									}}
									onzoom={(value) => (zoom = value)}
									ontap={() => (viewerBars.hidden = !viewerBars.hidden)}
									onclose={() => setOpen(false)}
									onerror={() => (failed = true)}
								/>
							{:else if current.kind === 'text'}
								<TextView
									bind:this={textView}
									src={current.src}
									fileName={current.fileName}
									source={markdownSource}
									onpreviewunavailable={() => (previewUnavailable = true)}
									location={current.location}
									onopenpath={(path) => {
										if (current?.location) openLinkedPath(current.location, path);
									}}
									onerror={() => (failed = true)}
								/>
							{:else if current.kind === 'office'}
								<OfficeView
									src={current.src}
									fileName={current.fileName}
									onerror={() => (failed = true)}
								/>
							{:else if current.kind === 'embed'}
								<!-- 動画サイトのプレイヤー (→ docs/ui.md「動画サイトの埋め込み」)。音声のプレイヤーは開いた時点で止める。
							     YouTube はリファラーの届かない埋め込みを断るので、オリジンだけは渡す。 -->
								<iframe
									src={current.src}
									title={current.title}
									class="size-full"
									allow="autoplay; encrypted-media; fullscreen; picture-in-picture"
									allowfullscreen
									referrerpolicy="strict-origin-when-cross-origin"
									onload={() => nowPlaying.pause()}
								></iframe>
							{:else if current.kind === 'image'}
								<img
									src={current.src}
									alt={current.title}
									class="size-full object-contain"
									onerror={() => (failed = true)}
								/>
							{:else}
								<VideoPlayer src={current.src} onerror={() => (failed = true)} />
							{/if}
						{/key}
					</div>

					{#if fileViewer.count > 1 && showArrows && !(current.kind === 'pdf' && viewerBars.hidden)}
						<!-- 前後のファイルへ。画像のビューアーと同じく、左右の端の中ほどに置く。 -->
						<WithTooltip
							onDark
							label={
								fileViewer.previousIsImage
									? m.image_viewer_previous_button()
									: m.file_viewer_previous_button()
							}
							shortcut="←"
						>
							{#snippet child({ props })}
								<button
									{...props}
									type="button"
									class={[
										viewerButtonClass,
										'absolute top-1/2 left-1 -translate-y-1/2 bg-black/50'
									]}
									disabled={fileViewer.leaving || fileViewer.index === 0}
									onclick={() => fileViewer.previous()}
								>
									<ChevronLeftIcon class="size-6" />
									<span class="sr-only">
										{fileViewer.previousIsImage
											? m.image_viewer_previous_button()
											: m.file_viewer_previous_button()}
									</span>
								</button>
							{/snippet}
						</WithTooltip>
						<WithTooltip
							onDark
							label={
								fileViewer.nextIsImage ? m.image_viewer_next_button() : m.file_viewer_next_button()
							}
							shortcut="→"
						>
							{#snippet child({ props })}
								<button
									{...props}
									type="button"
									class={[
										viewerButtonClass,
										'absolute top-1/2 right-1 -translate-y-1/2 bg-black/50'
									]}
									disabled={fileViewer.leaving || fileViewer.index === fileViewer.count - 1}
									onclick={() => fileViewer.next()}
								>
									<ChevronRightIcon class="size-6" />
									<span class="sr-only">
										{fileViewer.nextIsImage
											? m.image_viewer_next_button()
											: m.file_viewer_next_button()}
									</span>
								</button>
							{/snippet}
						</WithTooltip>
					{/if}
				</div>
			{/if}
		</DialogPrimitive.Content>
	</DialogPrimitive.Portal>
</DialogPrimitive.Root>
