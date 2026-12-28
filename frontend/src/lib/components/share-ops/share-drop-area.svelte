<script lang="ts">
	/**
	 * 共有の中の一覧。画面のどこかにファイルを重ねると一覧を枠で囲み、落とすと、選び終えた状態でアップロードのダイアログを開く
	 * (→ docs/ui.md「共有の中の画面」)。足せない場所 (`dir` が `null` か権限が無い) では受けない。
	 */
	import type { Snippet } from 'svelte';
	import { isFileDrag } from '#lib/file-drag.ts';
	import { markDroppedFolders } from '#lib/components/file-dropzone.svelte';
	import type { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import { canAddTo, lastSegment, type ShareDir } from '#lib/share-ops.ts';
	import * as m from '#lib/paraglide/messages.js';

	let { ops, dir, children }: { ops: ShareOpsState; dir: ShareDir | null; children: Snippet } =
		$props();

	let folderName = $derived(
		dir !== null && canAddTo(dir.access) ? lastSegment(dir.path, dir.shareName) : null
	);
	// 子要素への出入りでも発火するので、入った数を数え、0に戻ったら外へ出たとする (`file-dropzone.svelte` と同じ)。
	let dragDepth = $state(0);
	let dragging = $derived(dragDepth > 0 && folderName !== null);
	/** この画面の中のもの (行の画像など) を引いているか。画像のドラッグもファイルとして届くため。
	 * 引いている間に行が消えると `dragend` が届かないので、次に押したときにも戻す。 */
	let fromPage = false;

	function accepts(event: DragEvent): boolean {
		return (
			folderName !== null &&
			!fromPage &&
			isFileDrag(event) &&
			// 開いているダイアログやビューアーの後ろの一覧へは落とさせない。
			document.querySelector('[role="dialog"], [role="alertdialog"]') === null
		);
	}

	function handleDragEnter(event: DragEvent) {
		if (accepts(event)) dragDepth++;
	}

	function handleDragOver(event: DragEvent) {
		if (!accepts(event)) return;
		event.preventDefault();
		if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
	}

	function handleDragLeave() {
		dragDepth = Math.max(0, dragDepth - 1);
	}

	function handleDrop(event: DragEvent) {
		dragDepth = 0;
		if (!accepts(event) || !event.dataTransfer) return;
		event.preventDefault();
		if (event.dataTransfer.files.length === 0) return;
		markDroppedFolders(event.dataTransfer);
		ops.open({ kind: 'upload', files: event.dataTransfer.files });
	}
</script>

<svelte:window
	ondragstart={() => (fromPage = true)}
	ondragend={() => (fromPage = false)}
	onpointerdown={() => (fromPage = false)}
	ondragenter={handleDragEnter}
	ondragover={handleDragOver}
	ondragleave={handleDragLeave}
	ondrop={handleDrop}
/>

<!-- 一覧が短くても、枠が画面の下まで届くよう伸ばす。 -->
<div class="relative flex-1">
	{@render children()}
	{#if dragging}
		<div
			class="pointer-events-none absolute inset-x-3 inset-y-0 z-10 flex items-start justify-center rounded-xl border-2 border-dashed border-primary bg-primary/10"
		>
			<!-- 長い一覧でも見えるよう、画面の中ほどに留める。 -->
			<p
				class="sticky top-1/2 m-4 rounded-lg bg-popover px-5 py-3 text-center font-semibold wrap-anywhere text-popover-foreground shadow-md"
			>
				{m.shares_drop_note({ folder: folderName ?? '' })}
			</p>
		</div>
	{/if}
</div>
