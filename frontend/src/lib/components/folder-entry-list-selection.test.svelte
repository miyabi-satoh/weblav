<script lang="ts">
	// `folder-entry-list.svelte.spec.ts` で、選択を持つ画面の代わりに使う。
	import type { Snippet } from 'svelte';
	import { EntrySelection } from '#lib/entry-selection.svelte.ts';
	import FolderEntryList, { type FolderEntryRow } from './folder-entry-list.svelte';

	let { rows, onact }: { rows: FolderEntryRow[]; onact: (paths: string[]) => void } = $props();
	const selection = new EntrySelection(() => '');
</script>

{#snippet actions(picked: FolderEntryRow[])}
	<button type="button" onclick={() => onact(picked.map((row) => row.path))}>まとめて操作</button>
{/snippet}
{#snippet trailing(row: FolderEntryRow)}
	<button type="button">{row.entry.name} の操作</button>
{/snippet}

<FolderEntryList
	count
	{rows}
	dirHref={() => '#dir'}
	linksHref={() => undefined}
	{selection}
	selectionActions={actions as Snippet<[FolderEntryRow[], boolean]>}
	{trailing}
/>
