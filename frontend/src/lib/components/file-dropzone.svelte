<script lang="ts" module>
	/** ドロップされたもののうち、フォルダーだったもの。ブラウザーはフォルダーも `File` として渡すため。 */
	const droppedFolders = new WeakSet<File>();

	/**
	 * ドロップされたフォルダーか。フォルダーは中身を読めないので、送ると通信の失敗になる。
	 * 送る側が、送らずに理由を出せるようにする。
	 */
	export function isDroppedFolder(file: File): boolean {
		return droppedFolders.has(file);
	}

	/**
	 * ドロップされたもののうち、フォルダーに印を付ける。`files` だけでは、フォルダーと中身の空のファイルを見分けられないため、
	 * 同じ並びの `items` の項目に聞く (`webkitGetAsEntry` は drop の中でしか呼べない)。
	 */
	export function markDroppedFolders(transfer: DataTransfer) {
		const entries = Array.from(transfer.items).filter((item) => item.kind === 'file');
		Array.from(transfer.files).forEach((file, index) => {
			if (entries[index]?.webkitGetAsEntry()?.isDirectory) droppedFolders.add(file);
		});
	}
</script>

<script lang="ts">
	/**
	 * ファイル選択のドロップゾーン。`<input type=file>` を透明化して `label` 全体に
	 * 重ね、クリック・キーボードでの選択は input の標準動作に任せる。
	 * ドラッグ&ドロップだけを label に足す。
	 */
	import { cn } from '#lib/utils.ts';
	import UploadIcon from '@lucide/svelte/icons/upload';

	type Props = {
		id: string;
		files?: FileList;
		/** いくつも選べるようにする。選んだものは呼び出し側が並べるので、名前は出さず案内のままにする。 */
		multiple?: boolean;
		hint: string;
		class?: string;
	};

	let { id, files = $bindable(), multiple = false, hint, class: className }: Props = $props();

	let inputRef = $state<HTMLInputElement | null>(null);
	// dragenter/dragleaveは子要素への出入りでも発火するため、ネスト分を数えて
	// 0に戻ったときだけドラッグ中の表示を解く。
	let dragDepth = 0;
	let dragging = $state(false);

	function handleDragEnter(event: DragEvent) {
		event.preventDefault();
		dragDepth++;
		dragging = true;
	}

	function handleDragOver(event: DragEvent) {
		event.preventDefault();
	}

	function handleDragLeave(event: DragEvent) {
		event.preventDefault();
		dragDepth = Math.max(0, dragDepth - 1);
		if (dragDepth === 0) dragging = false;
	}

	function handleDrop(event: DragEvent) {
		event.preventDefault();
		dragDepth = 0;
		dragging = false;
		if (!event.dataTransfer) return;
		const dropped = event.dataTransfer.files;
		if (dropped.length > 0 && inputRef) {
			markDroppedFolders(event.dataTransfer);
			// input.files への代入で、input自体もbind:filesと同じ状態になる
			// (フォーム送信・再選択の見た目を input 側の値と一致させるため)。
			inputRef.files = dropped;
			files = dropped;
		}
	}

	// Escでドラッグをキャンセルされると dragleave/drop が発火せず dragDepth が
	// 戻らないため、ドラッグ中だけキーで明示的にリセットする。
	$effect(() => {
		if (!dragging) return;
		function handleKeydown(event: KeyboardEvent) {
			if (event.key !== 'Escape') return;
			dragDepth = 0;
			dragging = false;
		}
		window.addEventListener('keydown', handleKeydown);
		return () => window.removeEventListener('keydown', handleKeydown);
	});

	let fileName = $derived(multiple ? null : (files?.[0]?.name ?? null));
</script>

<label
	for={id}
	class={cn(
		'relative flex h-24 w-full cursor-pointer flex-col items-center justify-center gap-1 rounded-lg border border-dashed border-input bg-transparent px-4 text-center text-sm text-muted-foreground transition-colors hover:bg-accent/50',
		'has-focus-visible:border-ring has-focus-visible:ring-3 has-focus-visible:ring-ring/50',
		dragging && 'border-ring bg-accent/50 text-foreground',
		className
	)}
	ondragenter={handleDragEnter}
	ondragover={handleDragOver}
	ondragleave={handleDragLeave}
	ondrop={handleDrop}
>
	<UploadIcon class="size-5" aria-hidden="true" />
	{#if fileName}
		<span class="max-w-full truncate font-medium text-foreground">{fileName}</span>
	{:else}
		<span>{hint}</span>
	{/if}
	<input
		bind:this={inputRef}
		{id}
		type="file"
		class="absolute inset-0 h-full w-full cursor-pointer opacity-0"
		bind:files
		{multiple}
	/>
</label>
