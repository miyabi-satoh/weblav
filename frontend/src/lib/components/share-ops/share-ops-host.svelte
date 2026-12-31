<script lang="ts">
	/**
	 * 共有の中の操作のダイアログをまとめて置く。画面は `ShareOpsState` を作ってここに渡し、
	 * ⋮ (`share-row-menu-items.svelte`)・見出しの⋮ (`share-add-items.svelte`)・選んだものへの操作 (`share-selection-actions.svelte`) から開く。
	 */
	import { untrack } from 'svelte';
	import { client } from '#lib/api/client.ts';
	import { keepLast } from '#lib/keep-last.svelte.ts';
	import * as m from '#lib/paraglide/messages.js';
	import type { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import { lastSegment, type ShareTarget } from '#lib/share-ops.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import ShareDeleteDialog from './share-delete-dialog.svelte';
	import ShareListOnHomeDialog from './share-list-on-home-dialog.svelte';
	import ShareNameDialog from './share-name-dialog.svelte';
	import ShareTransferDialog from './share-transfer-dialog.svelte';
	import ShareUploadDialog from './share-upload-dialog.svelte';

	let {
		ops,
		isListed
	}: {
		ops: ShareOpsState;
		/** 名前が今の一覧に並んでいるか (→ `ShareUploadDialog`)。置いたものがいつも並ぶ画面では渡さない。 */
		isListed?: (name: string) => boolean;
	} = $props();

	let dir = $derived(ops.dir());
	let dialog = $derived(ops.dialog);
	let dirKey = $derived(`${dir.shareId}:${dir.path}`);

	// 戻るなどでフォルダーを移ったら閉じる。開いたままだと、アップロードや新しいフォルダーの行き先が移った先に変わるため。
	$effect.pre(() => {
		void dirKey;
		return () => ops.close();
	});

	const renameTarget = keepLast(() => (dialog?.kind === 'rename' ? dialog.target : null));
	// 移動・コピーは開くたびに作り直し、置き先の一覧を今いる場所から始める。
	let transfer = $state<{ op: 'move' | 'copy'; targets: ShareTarget[]; key: number } | null>(null);
	$effect.pre(() => {
		if (dialog?.kind === 'transfer') {
			const key = untrack(() => (transfer?.key ?? 0) + 1);
			transfer = { op: dialog.op, targets: dialog.targets, key };
		}
	});

	type Kind = NonNullable<typeof dialog>['kind'];

	function isOpen(kind: Kind): boolean {
		return ops.dialog?.kind === kind;
	}

	/** そのダイアログが自分で閉じたときだけ閉じる (ほかのダイアログに替わった後で閉じない)。 */
	function closeIf(kind: Kind, open: boolean) {
		if (!open && ops.dialog?.kind === kind) ops.close();
	}

	let deleteTargets = $derived(dialog?.kind === 'delete' ? dialog.targets : null);
	let listTarget = $derived(dialog?.kind === 'listOnHome' ? dialog.target : null);
</script>

<ShareUploadDialog
	bind:open={() => isOpen('upload'), (open) => closeIf('upload', open)}
	shareId={dir.shareId}
	path={dir.path}
	folderName={lastSegment(dir.path, dir.shareName)}
	maxBytes={dir.uploadMaxBytes}
	initialFiles={dialog?.kind === 'upload' ? dialog.files : undefined}
	{isListed}
	ondone={ops.onchanged}
/>

<ShareNameDialog
	bind:open={() => isOpen('newFolder'), (open) => closeIf('newFolder', open)}
	title={m.shares_new_folder_title()}
	submitLabel={m.shares_new_folder_submit()}
	request={(name) =>
		client.POST('/api/v1/shares/{id}/folders', {
			params: { path: { id: dir.shareId } },
			body: { path: dir.path, name }
		})
	}
	ondone={ops.onchanged}
/>

<ShareNameDialog
	bind:open={() => isOpen('rename'), (open) => closeIf('rename', open)}
	title={m.shares_rename_title({ name: renameTarget.value?.name ?? '' })}
	submitLabel={m.shares_rename_submit()}
	initialName={renameTarget.value?.name ?? ''}
	selectStem={renameTarget.value !== null && !renameTarget.value.isDir}
	request={(name) =>
		client.POST('/api/v1/shares/{id}/rename', {
			params: { path: { id: dir.shareId } },
			body: { path: renameTarget.value?.path ?? '', name }
		})
	}
	ondone={ops.onchanged}
/>

{#if transfer !== null}
	{#key transfer.key}
		<ShareTransferDialog
			bind:open={() => isOpen('transfer'), (open) => closeIf('transfer', open)}
			op={transfer.op}
			shareId={dir.shareId}
			dirPath={dir.path}
			targets={transfer.targets}
			shares={ops.shares()}
			errorDialog={ops.errorDialog}
			onstarted={() => ops.selection.stop()}
			ondone={ops.onchanged}
		/>
	{/key}
{/if}

<ShareDeleteDialog
	bind:targets={() => deleteTargets, (targets) => closeIf('delete', targets !== null)}
	shareId={dir.shareId}
	onstarted={() => ops.selection.stop()}
	ondone={ops.onchanged}
/>

<ShareListOnHomeDialog
	bind:target={() => listTarget, (target) => closeIf('listOnHome', target !== null)}
	shareId={dir.shareId}
	ondone={ops.onchanged}
/>

<ErrorDialog
	bind:open={ops.errorDialog.open}
	message={ops.errorDialog.message}
	title={ops.errorDialog.title}
/>
