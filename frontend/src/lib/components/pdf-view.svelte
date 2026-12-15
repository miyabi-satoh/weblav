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
		onerror
	}: {
		src: string;
		zoom: number | null;
		onscale: (scale: number, fit: number) => void;
		onerror: () => void;
	} = $props();
	let container: HTMLDivElement;
	let viewerElement: HTMLDivElement;
	let viewer = $state.raw<PDFViewer>();
	let fitScale = $state(1);
	let ready = $state(false);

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
				const updateFit = () => {
					if (!initialized || !firstPageWidth) return;
					fitScale = Math.min(Math.max(container.clientWidth - 32, 1), 896) / firstPageWidth;
					if (zoom === null) pdfViewer.currentScale = fitScale;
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
	$effect(() => {
		if (!viewer) return;
		viewer.currentScale = zoom ?? fitScale;
		onscale(viewer.currentScale, fitScale);
	});
</script>

<div class="pdf-container absolute inset-0 overflow-auto" bind:this={container}>
	<div class="pdfViewer" bind:this={viewerElement}></div>
</div>
{#if !ready}
	<div class="pointer-events-none absolute inset-0 flex items-center justify-center">
		<Spinner class="size-8 text-white" aria-label={m.common_loading()} />
	</div>
{/if}

<style>
	.pdf-container :global(.pdfViewer) {
		padding: 16px;
	}
	.pdf-container :global(.pdfViewer.removePageBorders .page) {
		margin: 0 auto 16px;
	}
	.pdf-container :global(.pdfViewer.removePageBorders .page:last-child) {
		margin-bottom: 0;
	}
</style>
