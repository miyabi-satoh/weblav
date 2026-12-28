/** ファイルを運ぶドラッグか。文字やリンクのドラッグには触らない。 */
export function isFileDrag(event: DragEvent): boolean {
	return event.dataTransfer?.types.includes('Files') ?? false;
}

/**
 * どこも受けなかったファイルのドロップを捨てる。何もしないと、ブラウザーが落としたファイルを開いて画面ごと移るため。
 * `file-dropzone.svelte` が受けたものは、そちらが先に止めているので触らない。`share-drop-area.svelte` は同じ window で後から聞き、
 * `dropEffect` を受ける形に上書きする。
 */
export function refuseFileDrop(event: DragEvent) {
	if (event.defaultPrevented || !isFileDrag(event)) return;
	event.preventDefault();
	if (event.dataTransfer) event.dataTransfer.dropEffect = 'none';
}
