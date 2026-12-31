<script lang="ts">
	/**
	 * 共有の中のものの削除 (→ docs/ui.md「共有の中の画面」)。開くと先にサーバーに確かめ、
	 * ごみ箱へ送れる場所かで文言を分け (送れなければ「元に戻せません」)、消すと開けなくなるホームのコンテンツを並べる。
	 * 消し始めたら裏で続く処理になるので、進み具合はルートのレイアウトの欄に任せて閉じる。
	 */
	import { client } from '#lib/api/client.ts';
	import { CheckedDialogState } from '#lib/checked-dialog-state.svelte.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { formatNumber } from '#lib/format.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { jobSubject, shareJobs } from '#lib/share-jobs.svelte.ts';
	import type { ShareTarget } from '#lib/share-ops.ts';
	import ConfirmDialog from '#lib/components/confirm-dialog.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import ListedContents from './listed-contents.svelte';

	let {
		targets = $bindable(),
		shareId,
		onstarted,
		ondone,
		forcePermanent = false
	}: {
		/** 消すもの。入れると確かめてから開き、閉じると `null` に戻す。 */
		targets: ShareTarget[] | null;
		shareId: number;
		/** 消し始めたとき。 */
		onstarted?: () => void;
		ondone: () => void | Promise<void>;
		forcePermanent?: boolean;
	} = $props();

	let busy = $state(false);
	const errorDialog = new ErrorDialogState(() => ondone());
	const dialog = new CheckedDialogState({
		target: () => targets,
		clearTarget: () => (targets = null),
		check: (current) =>
			errorDialog.attempt(() =>
				client.POST('/api/v1/shares/{id}/delete/check', {
					params: { path: { id: shareId } },
					body: { paths: current.map((target) => target.path) }
				})
			),
		onchecked: (data) => {
			// 前の対象の応答を待つ間に開き直しても、操作できるようにする。
			busy = false;
			return forcePermanent ? { ...data, trash: false } : data;
		}
	});

	async function confirm() {
		if (dialog.checked === null || busy) return;
		const opened = dialog.checked;
		const { target: doomed, result } = opened;
		// 待つ間に別の共有へ移ることがあるので、先に取っておく。後で読むと、完全に消し直す先が移った先の共有になる。
		const from = shareId;
		busy = true;
		try {
			const started = await errorDialog.attempt(() =>
				client.POST('/api/v1/shares/{id}/delete', {
					params: { path: { id: from } },
					body: { paths: doomed.map((target) => target.path), permanent: !result.trash }
				})
			);
			if (started?.data == null) return;
			onstarted?.();
			shareJobs.track(
				started.data.jobId,
				'delete',
				jobSubject(doomed),
				ondone,
				result.trash ? { shareId: from, targets: doomed, ondone } : undefined
			);
		} finally {
			// 待つ間に閉じて、ほかのものを消すために開き直していたら、そちらは閉じない。
			if (dialog.checked === opened) {
				dialog.close();
				busy = false;
			}
		}
	}
</script>

<ConfirmDialog
	bind:open={dialog.open}
	title={
		dialog.shown !== null && dialog.shown.target.length > 1
			? m.shares_delete_title_many({ count: formatNumber(dialog.shown.target.length) })
			: m.shares_delete_title({ name: dialog.shown?.target[0]?.name ?? '' })
	}
	{busy}
	onconfirm={confirm}
>
	{dialog.shown?.result.trash ? m.shares_delete_trash() : m.shares_delete_permanent()}
	{#snippet body()}
		{#if dialog.shown !== null && dialog.shown.result.listed.length > 0}
			<ListedContents note={m.shares_delete_listed_note()} listed={dialog.shown.result.listed} />
		{/if}
	{/snippet}
</ConfirmDialog>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
