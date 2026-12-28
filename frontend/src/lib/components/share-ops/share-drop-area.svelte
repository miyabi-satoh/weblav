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
	// 最後に入った要素。子要素への出入りでも発火し、次に入るのは前から出るより先なので、ここから出たときだけ外へ出たとする。
	// 入った数を数えると、重ねている間に行が消えたとき (出た通知が届かない) に、枠が残り続ける。
	let dragTarget = $state.raw<EventTarget | null>(null);
	let dragging = $derived(dragTarget !== null && folderName !== null);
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
		if (accepts(event)) dragTarget = event.target;
	}

	function handleDragOver(event: DragEvent) {
		if (!accepts(event)) return;
		event.preventDefault();
		if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
	}

	function handleDragLeave(event: DragEvent) {
		if (event.target === dragTarget) dragTarget = null;
	}

	function handleDrop(event: DragEvent) {
		dragTarget = null;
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
