<script lang="ts">
	/**
	 * 共有の削除の確認。共有の一覧の⋮と、共有の編集ページの「削除」の区画で同じものを出す。
	 */
	import { page } from '$app/state';
	import { client } from '#lib/api/client.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { formatNumber } from '#lib/format.ts';
	import { confirmPathClass } from '#lib/page-layout.ts';
	import { DeleteTargetState } from '#lib/delete-target.svelte.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { canAddRoots } from '#lib/root-location.ts';
	import ConfirmDialog from '#lib/components/confirm-dialog.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import type { components } from '#lib/api/schema.js';

	type Root = components['schemas']['RootResponse'];

	let {
		root = $bindable(),
		ondeleted
	}: {
		/** 消す共有。入れると開き、閉じると `null` に戻す。 */
		root: Root | null;
		ondeleted: () => void | Promise<void>;
	} = $props();

	// 追加し直せるのはサーバーの PC からだけなので、ほかの端末ではそう添える。
	let canAdd = $derived(canAddRoots(page.url.hostname, page.data.user));
	const errorDialog = new ErrorDialogState();
	const deletion = new DeleteTargetState(
		() => root,
		() => (root = null),
		errorDialog
	);
	let shown = $derived(deletion.shown.value);

	function handleDelete() {
		return deletion.run(
			(root) => client.DELETE('/api/v1/admin/roots/{id}', { params: { path: { id: root.id } } }),
			ondeleted
		);
	}
</script>

<ConfirmDialog
	bind:open={deletion.open}
	title={m.admin_roots_delete_confirm_title()}
	busy={deletion.deleting}
	onconfirm={handleDelete}
>
	{m.admin_roots_delete_confirm_description({ name: shown?.name ?? '' })}
	<span class={confirmPathClass}>{shown?.path ?? ''}</span>
	{#if shown !== null && shown.removedContentCount > 0}
		{m.admin_roots_delete_confirm_contents_note({
			count: formatNumber(shown.removedContentCount)
		})}
	{/if}
	{#if !canAdd}
		{m.admin_roots_delete_confirm_local_note()}
	{/if}
</ConfirmDialog>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
