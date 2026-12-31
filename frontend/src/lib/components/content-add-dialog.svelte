<script lang="ts">
	/**
	 * 閲覧の画面 (ホーム・グループ) から開く、管理画面と同じ追加の窓 (→ docs/ui.md「UI 全般」)。
	 * 種別は開く側のメニュー (`content-add-items.svelte`) で選ばせ、`openFor()` に渡す。
	 */
	import { tick } from 'svelte';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { fetchContentDialogData } from '#lib/content-dialog-data.ts';
	import type { components } from '#lib/api/schema.js';
	import ContentCreateDialog from '#lib/components/content-create-dialog.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';

	type Content = components['schemas']['AdminContentResponse'];
	type ContentType = components['schemas']['ContentType'];

	type Props = {
		/** 中に足すグループ。ホームなら `null` (ルート直下)。 */
		parentId: number | null;
	};

	let { parentId }: Props = $props();

	// 窓が親の公開範囲を重ねた見え方を出すのに、管理画面の一覧を使う。閲覧の画面の応答には祖先の公開範囲が無いため、
	// 押したときにだけ取る。
	let contents = $state<Content[]>([]);
	let hasSharedFolders = $state(false);
	let loading = $state(false);
	let createDialog = $state<ReturnType<typeof ContentCreateDialog>>();
	const errorDialog = new ErrorDialogState();

	export async function openFor(type: ContentType) {
		if (loading) return;
		loading = true;
		const openedFrom = parentId;
		try {
			const data = await fetchContentDialogData(errorDialog);
			// 取る間にほかのグループへ移っていたら、押した画面でないので開かない。
			if (!data || parentId !== openedFrom) return;
			contents = data.contents;
			hasSharedFolders = data.hasSharedFolders;
			const parent =
				parentId === null
					? null
					: (data.contents.find((content) => content.id === parentId) ?? null);
			// 窓が新しい一覧と共有の有無を受け取ってから開く。
			await tick();
			createDialog?.start(parent, type);
		} finally {
			loading = false;
		}
	}
</script>

<ContentCreateDialog bind:this={createDialog} {contents} {hasSharedFolders} />

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
