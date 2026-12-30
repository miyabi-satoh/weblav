<script lang="ts">
	import { resolve } from '$app/paths';
	import FolderIcon from '@lucide/svelte/icons/folder';
	import ListFilterIcon from '@lucide/svelte/icons/list-filter';
	import * as m from '#lib/paraglide/messages.js';

	// 一覧の表示を使うフォルダーで、フォルダーの表示と一覧の表示を行き来する (→ docs/folders.md「3つの見せ方」)。
	// 押すと画面が移るので、ボタンでなくリンクの組にする。今の表示を示すため、選んでいる側を淡い差し色で塗る。高さは並び順のドロップダウンと揃える。
	let { contentId, current }: { contentId: number; current: 'folder' | 'list' } = $props();

	let options = $derived([
		{
			value: 'folder' as const,
			label: m.contents_form_view_folder_label(),
			icon: FolderIcon,
			href: resolve('/folders/[id]', { id: String(contentId) })
		},
		{
			value: 'list' as const,
			label: m.contents_type_library(),
			icon: ListFilterIcon,
			href: resolve('/archives/[id]', { id: String(contentId) })
		}
	]);
</script>

<nav aria-label={m.folder_view_label()} class="inline-flex overflow-hidden rounded-md border">
	{#each options as option (option.value)}
		<a
			href={option.href}
			aria-current={option.value === current ? 'page' : undefined}
			data-state={option.value === current ? 'on' : 'off'}
			class="inline-flex h-14 items-center gap-2 bg-background px-4 text-sm text-muted-foreground not-first:border-l data-[state=on]:bg-primary/10 data-[state=on]:text-primary"
		>
			<option.icon class="size-5" strokeWidth={1.8} />
			{option.label}
		</a>
	{/each}
</nav>
