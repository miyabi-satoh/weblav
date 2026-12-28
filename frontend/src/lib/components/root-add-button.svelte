<script lang="ts">
	/**
	 * 「共有を追加...」。このパソコンに OS のフォルダー選択の窓を出し、選んだらすぐ追加して、その共有の編集ページへ移る
	 * (コンテンツの追加と同じく、名前や権限を続けて決められるように)。
	 * 名前はサーバーがフォルダー名で付け、重なるときは連番を付ける (→ docs/folders.md「選び方」)。
	 * 出すのは、追加できる場所 (`canAddRoots`) の管理者にだけ。
	 */
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { client } from '#lib/api/client.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { pickRootFolder } from '#lib/root-picker.ts';
	import * as m from '#lib/paraglide/messages.js';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';

	/** `adding` は、窓を開いてから、選ばれたフォルダーを登録し終えるまで。 */
	let { adding = $bindable(false) }: { adding?: boolean } = $props();
	const errorDialog = new ErrorDialogState();

	async function handleAdd() {
		if (adding) return;
		adding = true;
		try {
			const path = await pickRootFolder(errorDialog);
			// キャンセルか、失敗 (理由はダイアログに出してある)。
			if (path == null) return;
			const result = await errorDialog.attempt(() =>
				client.POST('/api/v1/admin/roots', { body: { path } })
			);
			if (result?.data) await goto(resolve('/admin/roots/[id]', { id: String(result.data.id) }));
		} finally {
			adding = false;
		}
	}
</script>

<LoadingButton type="button" loading={adding} onclick={handleAdd}>
	{m.admin_roots_add_button()}
</LoadingButton>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
