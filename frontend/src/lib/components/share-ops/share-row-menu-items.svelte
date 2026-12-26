<script lang="ts">
	/**
	 * 共有の中の行の ⋮ に並べる操作 (→ docs/ui.md「共有の中の画面」)。押してから断られるものは出さない (`shareRowActions`)。
	 * `RowActionsMenu` の中に置く。フォルダーのコンテンツの画面でも同じものを出す。
	 */
	import CopyIcon from '@lucide/svelte/icons/copy';
	import DownloadIcon from '@lucide/svelte/icons/download';
	import FolderInputIcon from '@lucide/svelte/icons/folder-input';
	import HouseIcon from '@lucide/svelte/icons/house';
	import TextCursorInputIcon from '@lucide/svelte/icons/text-cursor-input';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { shareDownloadHref } from '#lib/api/urls.ts';
	import * as m from '#lib/paraglide/messages.js';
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

{#each actions as action (action)}
	{#if action === 'rename'}
		<DropdownMenu.Item onSelect={() => ops.open({ kind: 'rename', target })}>
			<TextCursorInputIcon />{m.shares_rename_menu()}
		</DropdownMenu.Item>
	{:else if action === 'move'}
		<DropdownMenu.Item
			onSelect={() => ops.open({ kind: 'transfer', op: 'move', targets: [target] })}
		>
			<FolderInputIcon />{m.shares_move_menu()}
		</DropdownMenu.Item>
	{:else if action === 'copy'}
		<DropdownMenu.Item
			onSelect={() => ops.open({ kind: 'transfer', op: 'copy', targets: [target] })}
		>
			<CopyIcon />{m.shares_copy_menu()}
		</DropdownMenu.Item>
	{:else if action === 'download' && target.isDir}
		<DropdownMenu.Item onSelect={() => ops.download([target])}>
			<DownloadIcon />{m.action_download()}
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
					<DownloadIcon />{m.action_download()}
				</a>
			{/snippet}
		</DropdownMenu.Item>
	{:else if action === 'listOnHome'}
		<DropdownMenu.Item onSelect={() => ops.open({ kind: 'listOnHome', target })}>
			<HouseIcon />{m.shares_list_on_home_menu()}
		</DropdownMenu.Item>
	{:else if action === 'delete'}
		<DropdownMenu.Item
			variant="destructive"
			onSelect={() => ops.open({ kind: 'delete', targets: [target] })}
		>
			<TrashIcon />{m.action_delete()}
		</DropdownMenu.Item>
	{/if}
{/each}
