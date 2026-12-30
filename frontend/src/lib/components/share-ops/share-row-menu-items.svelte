<script lang="ts">
	/**
	 * 共有の中の行の ⋮ に並べる操作 (→ docs/ui.md「共有の中の画面」)。押してから断られるものは出さない (`shareRowActions`)。
	 * `RowActionsMenu` の中に置く。フォルダーのコンテンツの画面でも同じものを出す。
	 */
	import { shareDownloadHref } from '#lib/api/urls.ts';
	import { SHARE_ACTION_LOOKS } from '#lib/share-action-looks.ts';
	import type { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import { shareRowActions, type ShareAction, type ShareTarget } from '#lib/share-ops.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';

	let {
		ops,
		target,
		omit = []
	}: {
		ops: ShareOpsState;
		target: ShareTarget;
		/** 出さない操作 (その画面で別の口があるもの)。 */
		omit?: ShareAction[];
	} = $props();

	let dir = $derived(ops.dir());
	let actions = $derived(
		shareRowActions(dir.access, target, ops.copyDestinationExists).filter(
			(action) => !omit.includes(action)
		)
	);
</script>

{#snippet look(action: ShareAction)}
	{const { icon: Icon, label } = $derived(SHARE_ACTION_LOOKS[action])}
	<Icon />{label()}
{/snippet}

{#each actions as action (action)}
	{#if action === 'rename'}
		<DropdownMenu.Item onSelect={() => ops.open({ kind: 'rename', target })}>
			{@render look(action)}
		</DropdownMenu.Item>
	{:else if action === 'move'}
		<DropdownMenu.Item
			onSelect={() => ops.open({ kind: 'transfer', op: 'move', targets: [target] })}
		>
			{@render look(action)}
		</DropdownMenu.Item>
	{:else if action === 'copy'}
		<DropdownMenu.Item
			onSelect={() => ops.open({ kind: 'transfer', op: 'copy', targets: [target] })}
		>
			{@render look(action)}
		</DropdownMenu.Item>
	{:else if action === 'download' && target.isDir}
		<DropdownMenu.Item onSelect={() => ops.download([target])}>
			{@render look(action)}
		</DropdownMenu.Item>
	{:else if action === 'download'}
		<!-- 行を押すとビューアーで開くものも、ファイルとして手元に置けるようにする。API への直リンク (→ #lib/api/urls.ts)。 -->
		<DropdownMenu.Item>
			{#snippet child({ props })}
				<a
					href={shareDownloadHref(dir.shareId, target.path)}
					download={target.name}
					rel="external"
					{...props}
				>
					{@render look(action)}
				</a>
			{/snippet}
		</DropdownMenu.Item>
	{:else if action === 'listOnHome'}
		<DropdownMenu.Item onSelect={() => ops.open({ kind: 'listOnHome', target })}>
			{@render look(action)}
		</DropdownMenu.Item>
	{:else if action === 'delete'}
		<DropdownMenu.Item
			variant="destructive"
			onSelect={() => ops.open({ kind: 'delete', targets: [target] })}
		>
			{@render look(action)}
		</DropdownMenu.Item>
	{/if}
{/each}
