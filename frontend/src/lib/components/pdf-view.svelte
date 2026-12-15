<script lang="ts" module>
	/**
	 * 倍率の段階 (1 が実寸の 100%)。Chrome の PDF ビューアーと同じ Blink の段
	 * (`third_party/blink/common/page/page_zoom.cc` の `kPresetBrowserZoomFactors`。→ docs/ui.md「PDF・動画・テキストのビューアー」)。
	 * ボタンはこの段を1つずつ移り、ピンチとダブルタップは両端の間で変える。
	 */
	export const ZOOM_STEPS = [
		0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5
	];
</script>

<script lang="ts">
	import type { PDFDocumentLoadingTask } from 'pdfjs-dist/legacy/build/pdf.mjs';
	import type { PDFViewer } from 'pdfjs-dist/types/web/pdf_viewer';
	import { Spinner } from '#lib/components/ui/spinner/index.ts';
	import * as m from '#lib/paraglide/messages.js';

	// ADR: legacy は古い iPad にない API を補うので、modern では開けない PDF も開ける。
	let {
		src,
		zoom,
		onscale,
		onzoom,
		ontap,
		onerror
	}: {
		src: string;
		/** 倍率。`null` は幅に合わせる。 */
		zoom: number | null;
		/** 表示している倍率と、幅に合わせた倍率が変わった。 */
		onscale: (scale: number, fit: number) => void;
		/** ピンチかダブルタップで倍率を変えた。`null` は幅に合わせた。 */
		onzoom: (scale: number | null) => void;
		/** 指で1回タップした (帯の出し入れ)。 */
		ontap: () => void;
		onerror: () => void;
	} = $props();
	let container: HTMLDivElement;
	let viewerElement: HTMLDivElement;
	let viewer = $state.raw<PDFViewer>();
	let fitScale = $state(1);
	let ready = $state(false);

	/**
	 * 倍率を変える。先頭を見ていれば、先頭のまま保つ。
	 * FIX: pdf.js は倍率を変えるとページの上端までスクロールし、帯の分の余白 (下の `padding`) を飛ばして帯の下に隠すため。
	 */
	function setScale(target: PDFViewer, scale: number) {
		const atTop = container.scrollTop <= 0;
		target.currentScale = scale;
		if (atTop) container.scrollTop = 0;
	}

	const MIN_SCALE = ZOOM_STEPS[0];
	const MAX_SCALE = ZOOM_STEPS[ZOOM_STEPS.length - 1];
	/** ピンチの間、描き直しを待つ時間 (ms)。pdf.js のビューアーの `defaultZoomDelay` と同じ。 */
	const DRAWING_DELAY = 400;
	/** 2回のタップをダブルタップとみなす間隔 (ms) と、指の位置のずれ (px)。 */
	const DOUBLE_TAP_MS = 300;
	const DOUBLE_TAP_SLOP = 30;
	/** ダブルタップで拡大する倍率 (幅に合わせた倍率に対して)。PhotoSwipe の `secondary` と同じ 2.5 倍。 */
	const DOUBLE_TAP_ZOOM = 2.5;

	$effect(() => {
		const url = src;
		const abort = new AbortController();
		let task: PDFDocumentLoadingTask | undefined;
		let instance: PDFViewer | undefined;
		let observer: ResizeObserver | undefined;
		let style: HTMLStyleElement | undefined;
		let firstPageWidth = 0;
		let initialized = false;
		void (async () => {
			try {
				const [pdfjs, { default: workerSrc }, { default: assets }, { default: css }] =
					await Promise.all([
						import('pdfjs-dist/legacy/build/pdf.mjs'),
						import('pdfjs-dist/legacy/build/pdf.worker.min.mjs?url'),
						import('virtual:pdfjs-assets'),
						import('pdfjs-dist/legacy/web/pdf_viewer.css?inline')
					]);
				// FIX: pdf_viewer.mjs は読み込んだ時点で、pdf.mjs が置く `globalThis.pdfjsLib` を読む。
				// 並べて読み込むと、先に評価されたときに `AbortException` を取れずに落ちるので、pdf.mjs の後に読む。
				const web = await import('pdfjs-dist/legacy/web/pdf_viewer.mjs');
				if (abort.signal.aborted) return;
				style = document.createElement('style');
				style.textContent = css.replaceAll(':root', '.pdf-container');
				document.head.append(style);
				pdfjs.GlobalWorkerOptions.workerSrc = workerSrc;
				const eventBus = new web.EventBus();
				const linkService = new web.PDFLinkService({
					eventBus,
					externalLinkTarget: web.LinkTarget.BLANK
				});
				const options = {
					container,
					viewer: viewerElement,
					eventBus,
					linkService,
					removePageBorders: true,
					annotationEditorMode: pdfjs.AnnotationEditorType.DISABLE,
					abortSignal: abort.signal
				};
				instance = new web.PDFViewer(options);
				linkService.setViewer(instance);
				const pdfViewer = instance;
				eventBus.on('scalechanging', ({ scale }: { scale: number }) => onscale(scale, fitScale));
				// ADR: タッチ向けのビューアー (写真・Acrobat・Chrome の Android 版) と同じく、ピンチとダブルタップで倍率を変える
				// (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
				// pdf.js の完成品のビューアー (`web/app.js` の `touchPinchCallback`) と同じく、`TouchManager` で受けて描き直す。
				// ブラウザーの拡大に任せると、帯ごと大きくなり、描いた画像を引き伸ばすので字がぼやける。
				let unusedFactor = 1;
				let lastTap: { time: number; x: number; y: number } | undefined;
				let tapTimer: ReturnType<typeof setTimeout> | undefined;
				let pointerType = '';
				new pdfjs.TouchManager({
					container,
					signal: abort.signal,
					onPinching: (
						origin: [number, number],
						previousDistance: number,
						distance: number,
						panX: number,
						panY: number
					) => {
						const previous = pdfViewer.currentScale;
						// 丸めた分を次に持ち越す (`app.js` の `_accumulateFactor` と同じ)。
						const target = Math.min(
							Math.max(previous * (distance / previousDistance) * unusedFactor, MIN_SCALE),
							MAX_SCALE
						);
						const next = Math.round(target * 100) / 100;
						unusedFactor = target / next;
						pdfViewer.updateScale({
							drawingDelay: DRAWING_DELAY,
							scaleFactor: next / previous,
							origin,
							pan: [panX, panY]
						});
						onzoom(pdfViewer.currentScale);
					},
					// タップの後すぐにピンチを始めたら、帯を出し入れしない。
					onPinchStart: () => {
						clearTimeout(tapTimer);
						lastTap = undefined;
					},
					onPinchEnd: () => {
						unusedFactor = 1;
						// 幅に合わせた大きさの近くで止めたら、幅に合わせた状態に戻す (窓の幅が変わったら合わせ直す)。
						if (Math.abs(pdfViewer.currentScale - fitScale) < 0.01) onzoom(null);
					},
					onPanning: (dx: number, dy: number) => pdfViewer.panBy(dx, dy)
				});
				abort.signal.addEventListener('abort', () => clearTimeout(tapTimer));
				container.addEventListener('pointerdown', (event) => (pointerType = event.pointerType), {
					signal: abort.signal
				});
				// タップの判定はブラウザーの `click` に任せる。スクロール・ピンチ・慣性のスクロールを止めたタッチでは出ないため。
				container.addEventListener(
					'click',
					(event) => {
						// 指でないとき (マウスのクリック・キーボード) と、リンクやフォームの部品を押したときは何もしない。
						// click は今のブラウザーでは PointerEvent で、キーボードで押したときの `pointerType` は空。
						const type = event instanceof PointerEvent ? event.pointerType : pointerType;
						if (
							type !== 'touch' ||
							(event.target instanceof Element &&
								event.target.closest('a, button, input, select, textarea, label'))
						)
							return;
						const tap = { time: event.timeStamp, x: event.clientX, y: event.clientY };
						if (
							lastTap &&
							tap.time - lastTap.time < DOUBLE_TAP_MS &&
							Math.hypot(tap.x - lastTap.x, tap.y - lastTap.y) < DOUBLE_TAP_SLOP
						) {
							clearTimeout(tapTimer);
							lastTap = undefined;
							// 幅に合わせた大きさなら押した所を中心に拡大し、拡大していれば幅に合わせた大きさに戻す (PhotoSwipe と同じ)。
							if (pdfViewer.currentScale > fitScale + 0.01) {
								// `updateScale` は倍率を小数2桁に丸めるので、幅に合わせるときは倍率をそのまま入れる。
								setScale(pdfViewer, fitScale);
								onzoom(null);
							} else {
								pdfViewer.updateScale({
									scaleFactor:
										Math.min(fitScale * DOUBLE_TAP_ZOOM, MAX_SCALE) / pdfViewer.currentScale,
									origin: [tap.x, tap.y]
								});
								onzoom(pdfViewer.currentScale);
							}
							return;
						}
						lastTap = tap;
						// ダブルタップの2回目を待ってから、帯を出し入れする。
						clearTimeout(tapTimer);
						tapTimer = setTimeout(ontap, DOUBLE_TAP_MS);
					},
					{ signal: abort.signal }
				);
				const updateFit = () => {
					if (!initialized || !firstPageWidth) return;
					fitScale = Math.min(Math.max(container.clientWidth - 32, 1), 896) / firstPageWidth;
					if (zoom === null) setScale(pdfViewer, fitScale);
					onscale(pdfViewer.currentScale, fitScale);
				};
				eventBus.on('pagesinit', () => {
					for (let i = 0; i < pdfViewer.pagesCount; i++) {
						pdfViewer.getPageView(i).div.removeAttribute('data-l10n-id');
						pdfViewer
							.getPageView(i)
							.div.setAttribute('aria-label', m.file_viewer_pdf_page({ page: String(i + 1) }));
					}
					initialized = true;
					updateFit();
					viewer = pdfViewer;
					ready = true;
				});
				task = pdfjs.getDocument({
					url,
					cMapUrl: assets.cmaps,
					wasmUrl: assets.wasm,
					iccUrl: assets.iccs
				});
				const doc = await task.promise;
				const first = await doc.getPage(1);
				if (abort.signal.aborted) return;
				firstPageWidth = first.getViewport({ scale: 96 / 72 }).width;
				linkService.setDocument(doc);
				pdfViewer.setDocument(doc);
				observer = new ResizeObserver(updateFit);
				observer.observe(container);
			} catch {
				if (!abort.signal.aborted) onerror();
			}
		})();
		return () => {
			abort.abort();
			observer?.disconnect();
			style?.remove();
			instance?.setDocument(null);
			viewer = undefined;
			void task?.destroy();
		};
	});
	// ボタンで選んだ倍率と、幅に合わせた倍率を写す。ピンチで変えた倍率は、もう表示と同じなので何もしない。
	$effect(() => {
		if (!viewer) return;
		const target = zoom ?? fitScale;
		if (Math.abs(viewer.currentScale - target) > 0.001) setScale(viewer, target);
	});
</script>

<!-- ブラウザーのピンチの拡大とダブルタップの拡大を止め、上のピンチの処理で倍率を変える。 -->
<div
	class="pdf-container absolute inset-0 touch-pan-x touch-pan-y overflow-auto"
	bind:this={container}
>
	<div class="pdfViewer" bind:this={viewerElement}></div>
</div>
{#if !ready}
	<div class="pointer-events-none absolute inset-0 flex items-center justify-center">
		<Spinner class="size-8 text-white" aria-label={m.common_loading()} />
	</div>
{/if}

<style>
	/* 上の帯は PDF に重ねて置き、タップで隠す (→ file-viewer.svelte)。開いたときに帯の下から見せるよう、帯の高さを空ける。 */
	.pdf-container :global(.pdfViewer) {
		padding: calc(3.25rem + 16px) 16px 16px;
	}
	@media (min-width: 48rem) {
		.pdf-container :global(.pdfViewer) {
			padding-top: calc(3.5rem + 16px);
		}
	}
	.pdf-container :global(.pdfViewer.removePageBorders .page) {
		margin: 0 auto 16px;
	}
	.pdf-container :global(.pdfViewer.removePageBorders .page:last-child) {
		margin-bottom: 0;
	}
</style>
