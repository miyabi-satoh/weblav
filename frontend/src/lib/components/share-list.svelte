<script lang="ts">
	import HardDriveIcon from '@lucide/svelte/icons/hard-drive';
	import ListMinusIcon from '@lucide/svelte/icons/list-minus';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import { page } from '$app/state';
	import { refreshAll } from '$app/navigation';
	import { isAdmin } from '#lib/auth.ts';
	import { client } from '#lib/api/client.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { browseLayout } from '#lib/browse-layout.svelte.ts';
	import { shareAccessMark } from '#lib/row-marks.ts';
	import RowMark from '#lib/components/row-mark.svelte';
	import ListCountRow from '#lib/components/list-count-row.svelte';
	import RowActionsMenu from '#lib/components/row-actions-menu.svelte';
	import RowEditMenuItem from '#lib/components/row-edit-menu-item.svelte';
	import RootDeleteDialog from '#lib/components/root-delete-dialog.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import {
		browseItemClass,
		browseListClass,
		browseRowClass,
		browseRowPressClass,
		browseRowTextClass,
		browseRowTitleClass,
		rowMenuSlotClass
	} from '#lib/list-row.ts';
	import { resolve } from '$app/paths';
	import ListRowIcon from '#lib/components/list-row-icon.svelte';
	import ListRowSubtitle from '#lib/components/list-row-subtitle.svelte';
	import * as m from '#lib/paraglide/messages.js';
	import type { components } from '#lib/api/schema.js';

	type Share = components['schemas']['ShareResponse'];

	// ログインした人が使える共有の行。ホームの「共有」の区画と、共有の一覧 (`/shares`) で同じ行にする。
	let {
		shares,
		count = false,
		home = false
	}: {
		shares: Share[];
		/** 一覧の頭に件数の行を出す。`/shares` だけで使い、ホームの「共有」の区画では出さない。 */
		count?: boolean;
		/** ホームの区画か。管理者の行の⋮に「ホームから外す」を足す (→ docs/ui.md「UI 全般」)。 */
		home?: boolean;
	} = $props();
	let deletingRoot = $state<components['schemas']['RootResponse'] | null>(null);
	const errorDialog = new ErrorDialogState();
	async function deleteShare(id: number) {
		const result = await errorDialog.attempt(() => client.GET('/api/v1/admin/roots'));
		if (result?.data) deletingRoot = result.data.find((root) => root.id === id) ?? null;
	}

	let takingOff = $state(false);
	// 行が消えて結果が見え、編集ページで戻せるので、確認もトーストも出さない。
	async function takeOffHome(id: number) {
		if (takingOff) return;
		takingOff = true;
		try {
			await errorDialog.attempt(
				() =>
					client.PUT('/api/v1/admin/roots/{id}/home', {
						params: { path: { id } },
						body: { onHome: false }
					}),
				() => refreshAll()
			);
		} finally {
			takingOff = false;
		}
	}
</script>

{#if count && shares.length > 0}<ListCountRow total={shares.length} />{/if}
<ul class={browseListClass()}>
	{#each shares as share (share.id)}
		{@const mark = shareAccessMark(share.access)}
		<li class={browseItemClass()}>
			<div class={browseRowClass()}>
				<ListRowIcon icon={HardDriveIcon} />
				<span class={browseRowTextClass()}>
					<a href={resolve('/shares/[id]', { id: String(share.id) })} class={browseRowPressClass()}>
						<span class={browseRowTitleClass()}>{share.name}</span>
					</a>
					<ListRowSubtitle mark={browseLayout.tile ? mark : undefined} />
				</span>
				{#if mark && !browseLayout.tile}<RowMark {...mark} />{/if}
				{#if isAdmin(page.data.user)}
					<span class={rowMenuSlotClass()}>
						<RowActionsMenu name={share.name}>
							<RowEditMenuItem href={resolve('/admin/roots/[id]', { id: String(share.id) })} />
							{#if home}
								<DropdownMenu.Item onSelect={() => takeOffHome(share.id)}>
									<ListMinusIcon />{m.shares_remove_from_home_menu()}
								</DropdownMenu.Item>
							{/if}
							<DropdownMenu.Item variant="destructive" onSelect={() => deleteShare(share.id)}>
								<TrashIcon />{m.action_delete()}
							</DropdownMenu.Item>
						</RowActionsMenu>
					</span>
				{/if}
			</div>
		</li>
	{/each}
</ul>
<RootDeleteDialog bind:root={deletingRoot} ondeleted={refreshAll} />
<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
