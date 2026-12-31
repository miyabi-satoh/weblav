<script lang="ts">
	/**
	 * 「バックアップから戻す...」のボタンと確認ダイアログ (→ docs/access.md「バックアップとリストア」)。
	 *
	 * ファイルを選んだらまず受け取らせ (`stage`)、返った目録 (作った日時と版) を確認に出してから戻す。
	 */
	import type { Snippet } from 'svelte';
	import type { ApiResult } from '#lib/api/client.ts';
	import { thrownMessage } from '#lib/api/errors.ts';
	import type { components } from '#lib/api/schema.js';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { formatDateTime } from '#lib/format.ts';
	import * as m from '#lib/paraglide/messages.js';
	import ConfirmDialog from '#lib/components/confirm-dialog.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';

	type Staged = components['schemas']['StagedBackupResponse'];
	type Restored = components['schemas']['RestoreBackupResponse'];

	type Props = {
		stage: (body: FormData) => Promise<ApiResult<Staged>>;
		restore: (id: string) => Promise<ApiResult<Restored>>;
		/** 戻し終えたあとの後処理 (戻せなかった設定の案内・ログインへ送るなど)。 */
		onrestored: (restored: Restored) => void | Promise<void>;
		/** 確認ダイアログの説明に足す文 (ログインし直す旨など)。引数は、戻すと変わるときの新しいポート。 */
		confirmNote?: Snippet<[newPort: number | null]>;
		class?: string;
	};

	let { stage, restore, onrestored, confirmNote, class: className }: Props = $props();

	let fileInput = $state<HTMLInputElement | null>(null);
	let staging = $state(false);
	let restoring = $state(false);
	let staged = $state<Staged | null>(null);
	let confirmOpen = $state(false);
	const errorDialog = new ErrorDialogState();

	function showFailure(result: ApiResult) {
		// 受け取ったものの期限切れ。
		if (result.response.status === 404) errorDialog.show(m.backup_restore_expired());
		// ライブラリをスキャンしている間は戻せない (→ docs/access.md「バックアップとリストア」)。
		else if (result.response.status === 409) errorDialog.show(m.backup_restore_scanning());
		else errorDialog.showError(result.error);
	}

	async function handleFileChange() {
		const file = fileInput?.files?.[0];
		// 同じファイルを選び直しても change が起きるように空けておく。
		if (fileInput) fileInput.value = '';
		if (!file || staging) return;
		staging = true;

		try {
			const body = new FormData();
			body.append('file', file);
			const result = await stage(body);
			if (!result.response.ok || !result.data) {
				showFailure(result);
				return;
			}
			staged = result.data;
			confirmOpen = true;
		} catch (e) {
			errorDialog.show(thrownMessage(e));
		} finally {
			staging = false;
		}
	}

	async function handleConfirm() {
		if (!staged || restoring) return;
		restoring = true;

		try {
			const result = await restore(staged.id);
			if (!result.response.ok || !result.data) {
				confirmOpen = false;
				showFailure(result);
				return;
			}
			confirmOpen = false;
			await onrestored(result.data);
		} catch (e) {
			confirmOpen = false;
			errorDialog.show(thrownMessage(e));
		} finally {
			restoring = false;
		}
	}
</script>

<div class={className}>
	<LoadingButton variant="outline" loading={staging} onclick={() => fileInput?.click()}>
		{m.backup_restore()}
	</LoadingButton>
	<!-- ボタンから開く。見せないので読み上げからも外す。 -->
	<input
		bind:this={fileInput}
		type="file"
		accept=".zip,application/zip"
		class="hidden"
		tabindex="-1"
		aria-hidden="true"
		onchange={handleFileChange}
	/>
</div>

<ConfirmDialog
	bind:open={confirmOpen}
	title={m.backup_restore_confirm_title()}
	busy={restoring}
	onconfirm={handleConfirm}
	confirmLabel={m.backup_restore_confirm()}
>
	{#if staged}
		{m.backup_restore_confirm_description({
			createdAt: formatDateTime(staged.createdAt * 1000),
			appVersion: staged.appVersion
		})}
		{#if confirmNote}
			<span class="mt-2 block">{@render confirmNote(staged.newPort ?? null)}</span>
		{/if}
	{/if}
</ConfirmDialog>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
