<script lang="ts">
	import type { PDFDocumentLoadingTask } from 'pdfjs-dist/legacy/build/pdf.mjs';
	import type { PDFViewer } from 'pdfjs-dist/types/web/pdf_viewer';
	import { Spinner } from '#lib/components/ui/spinner/index.ts';
	import * as m from '#lib/paraglide/messages.js';
	import {
		KEY_PAN_STEP,
		DOUBLE_TAP_ZOOM,
		FIT_TOLERANCE,
		MAX_ZOOM,
		ZOOM_STEPS,
		wheelZoomFactor
	} from '#lib/viewer-zoom.ts';

	// ADR: legacy は古い iPad にない API を補うので、modern では開けない PDF も開ける。
	let {
		src,
		zoom,
		onscale,
		onzoom,
		ontap,
		onclose,
		onerror
	}: {
		src: string;
		/** 倍率。`null` は幅に合わせる。 */
		zoom: number | null;
		/** 表示している倍率と、幅に合わせた倍率が変わった。 */
		onscale: (scale: number, fit: number) => void;
		/** ピンチ・ダブルタップ・Ctrl を押しながらのホイール・z キーで倍率を変えた。`null` は幅に合わせた。 */
		onzoom: (scale: number | null) => void;
		/** 指で1回タップした (帯の出し入れ)。 */
		ontap: () => void;
		/** 合わせた大きさからすぼめて閉じた。 */
		onclose: () => void;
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
	function isFit(target: PDFViewer): boolean {
		return Math.abs(target.currentScale - fitScale) < FIT_TOLERANCE;
	}

	/**
	 * ダブルタップと z キー。幅に合わせた大きさなら `origin` を中心に3倍に寄せ、それ以外 (拡大・縮小している) なら
	 * 幅に合わせた大きさに戻す (画像のビューアーの PhotoSwipe の `toggleZoom` と同じ。→ docs/ui.md「ビューアーの操作」)。
	 */
	function toggleZoomAt(target: PDFViewer, origin: [number, number]) {
		if (isFit(target)) {
			target.updateScale({
				scaleFactor: Math.min(fitScale * DOUBLE_TAP_ZOOM, MAX_ZOOM) / target.currentScale,
				origin
			});
			onzoom(target.currentScale);
		} else {
			// `updateScale` は倍率を小数2桁に丸めるので、幅に合わせるときは倍率をそのまま入れる。
			setScale(target, fitScale);
			onzoom(null);
		}
	}

	/**
	 * 矢印キーで表示を動かす (→ file-viewer.svelte)。PDF の枠にフォーカスが無いと、ブラウザーは矢印キーで枠をスクロールしないため。
	 * 動かす量は、画像のビューアーの PhotoSwipe が矢印キーで動かすのと同じ `KEY_PAN_STEP`。
	 */
	export function scrollByKey(dx: number, dy: number) {
		container.scrollBy({ left: dx * KEY_PAN_STEP, top: dy * KEY_PAN_STEP });
	}

	/** z キーで、見えている所の中央を中心に切り替える (→ file-viewer.svelte)。 */
	export function toggleZoom() {
		if (!viewer) return;
		const box = container.getBoundingClientRect();
		toggleZoomAt(viewer, [box.left + box.width / 2, box.top + box.height / 2]);
	}

	/** ピンチの間、描き直しを待つ時間 (ms)。pdf.js のビューアーの `defaultZoomDelay` と同じ。 */
	const DRAWING_DELAY = 400;
	/** 2回のタップをダブルタップとみなす間隔 (ms) と、指の位置のずれ (px)。 */
	const DOUBLE_TAP_MS = 300;
	const DOUBLE_TAP_SLOP = 30;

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
				// ADR: タッチ向けのビューアー (写真・Acrobat・Chrome の Android 版) と画像のビューアーと同じく、ピンチとダブルタップで倍率を変える
				// (→ docs/ui.md「ビューアーの操作」)。
				// pdf.js の完成品のビューアー (`web/app.js` の `touchPinchCallback`) と同じく、`TouchManager` で受けて描き直す。
				// ブラウザーの拡大に任せると、帯ごと大きくなり、描いた画像を引き伸ばすので字がぼやける。
				let unusedFactor = 1;
				let lastTap: { time: number; x: number; y: number } | undefined;
				let tapTimer: ReturnType<typeof setTimeout> | undefined;
				let pointerType = '';
				/** 今のピンチで縮められる下限。合わせた大きさより小さくしているときは、その大きさ (ボタンで 25% まで縮められる)。 */
				let pinchFloor = 0;
				/**
				 * 今のピンチで、すぼめると閉じるか。合わせた大きさから始め、その間に合わせた大きさを越えて広げていないとき
				 * (画像のビューアーの PhotoSwipe の `pinchToClose` と同じ条件。→ docs/ui.md「ビューアーの操作」)。
				 */
				let pinchMayClose = false;
				// Ctrl を押しながらのホイールとトラックパッドのピンチで、ポインターの所を中心に拡大・縮小する
				// (画像のビューアーの PhotoSwipe・Chrome の PDF ビューアーと同じ)。止めないと、ブラウザーがページごと拡大する。
				// pdf.js は倍率を小数2桁に丸めるので、1回分が小さいトラックパッドでも進むよう、丸める前の倍率を持ち越す
				// (ピンチの `unusedFactor` と同じ)。ほかの操作で倍率が変わったら、今の倍率から数え直す。
				let wheelScale: number | undefined;
				let wheelEndTimer: ReturnType<typeof setTimeout> | undefined;
				abort.signal.addEventListener('abort', () => clearTimeout(wheelEndTimer));
				container.addEventListener(
					'wheel',
					(event) => {
						if (!event.ctrlKey) return;
						event.preventDefault();
						const current = pdfViewer.currentScale;
						const base =
							wheelScale !== undefined && Math.abs(wheelScale - current) < 0.01
								? wheelScale
								: current;
						wheelScale = Math.min(Math.max(base * wheelZoomFactor(event), MIN_SCALE), MAX_ZOOM);
						pdfViewer.updateScale({
							drawingDelay: DRAWING_DELAY,
							scaleFactor: wheelScale / current,
							origin: [event.clientX, event.clientY]
						});
						onzoom(pdfViewer.currentScale);
						// 回し終えて幅に合わせた大きさの近くにいたら、幅に合わせた状態にする (ウィンドウの幅に追従させる。ピンチと同じ)。
						// 回している間に合わせると、持ち越した倍率と食い違って少しずつは動かせなくなり、ポインターの所もずれるため。
						clearTimeout(wheelEndTimer);
						wheelEndTimer = setTimeout(() => {
							if (isFit(pdfViewer)) onzoom(null);
						}, DRAWING_DELAY);
					},
					{ passive: false, signal: abort.signal }
				);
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
						// 閉じられるピンチでは、合わせた大きさより小さくし、薄れて見えなくなる大きさ (1/6) まで縮める。
						const target = Math.min(
							Math.max(
								previous * (distance / previousDistance) * unusedFactor,
								pinchMayClose ? fitScale / 6 : pinchFloor
							),
							MAX_ZOOM
						);
						const next = Math.round(target * 100) / 100;
						// PhotoSwipe と同じく、合わせた大きさの 1/15 を越えて広げたら、このピンチでは閉じない。
						if (next > fitScale + fitScale / 15) pinchMayClose = false;
						// 閉じる向きにすぼめている間は、PhotoSwipe が背景を薄めるのと同じ割合で PDF を薄める。
						viewerElement.style.opacity =
							pinchMayClose && next < fitScale
								? String(Math.max(0, 1 - (fitScale - next) / (fitScale / 1.2)))
								: '';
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
						// ホイールの直後にピンチを始めたら、ホイールの後の合わせ直しはしない (ピンチの終わりに合わせ直す)。
						clearTimeout(wheelEndTimer);
						pinchFloor = Math.min(fitScale, pdfViewer.currentScale);
						pinchMayClose = isFit(pdfViewer);
						clearTimeout(tapTimer);
						lastTap = undefined;
					},
					onPinchEnd: () => {
						unusedFactor = 1;
						if (
							pdfViewer.currentScale < fitScale - FIT_TOLERANCE &&
							pinchFloor >= fitScale - FIT_TOLERANCE
						) {
							// 閉じるときは、薄めたまま閉じる (濃く戻してから消えると、ちらついて見える)。
							if (pinchMayClose) {
								onclose();
								return;
							}
							viewerElement.style.opacity = '';
							// 閉じないピンチで合わせた大きさより小さくなったら、合わせた大きさに戻す。
							setScale(pdfViewer, fitScale);
							onzoom(null);
							return;
						}
						viewerElement.style.opacity = '';
						// 幅に合わせた大きさの近くで止めたら、幅に合わせた状態に戻す (窓の幅が変わったら合わせ直す)。
						if (isFit(pdfViewer)) onzoom(null);
					},
					onPanning: (dx: number, dy: number) => pdfViewer.panBy(dx, dy)
				});
				abort.signal.addEventListener('abort', () => clearTimeout(tapTimer));
				// 指で押したかは、click でなく直前の pointerdown の `pointerType` で見る。
				// FIX: iOS の Safari は、タップの click の `pointerType` を `mouse` にする (WebKit の bug 282988。18.2 より前は
				// click が PointerEvent でない)。pdf.js の `TouchManager` は指の pointerdown を捕捉の段階で止める (`stopPropagation`)
				// ので、同じ枠の捕捉の段階で受ける。
				container.addEventListener('pointerdown', (event) => (pointerType = event.pointerType), {
					capture: true,
					signal: abort.signal
				});
				// FIX: 指のタップの mousedown は、pdf.js の文字の層に渡さない。渡すと、pdf.js が文字の選択のための覆い (`endOfContent`) を
				// 広げ、mousedown と mouseup が別の要素に届く。WebKit はそのとき、続けたタップの2回目の click を出さず
				// (Playwright 1.66 の WebKit で確かめた)、ダブルタップにならない。長押しでの選択は、pdf.js が selectionchange で受ける。
				container.addEventListener(
					'mousedown',
					(event) => {
						if (pointerType === 'touch') event.stopPropagation();
					},
					{ capture: true, signal: abort.signal }
				);
				// タップの判定はブラウザーの `click` に任せる。スクロール・ピンチ・慣性のスクロールを止めたタッチでは出ないため。
				container.addEventListener(
					'click',
					(event) => {
						// 指でないとき (マウスのクリック・キーボード) と、リンクやフォームの部品を押したときは何もしない。
						// キーボードで押した click は `detail` が 0 (直前の pointerdown が指でも、指のタップではない)。
						if (
							event.detail === 0 ||
							pointerType !== 'touch' ||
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
							toggleZoomAt(pdfViewer, [tap.x, tap.y]);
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
