<script lang="ts" module>
	import type { components } from '#lib/api/schema.js';
	import type { PickedDir } from './share-dir-picker.svelte';
	import { accessAtLeast, type ShareTarget } from '#lib/share-ops.ts';

	type TransferOp = components['schemas']['TransferOp'];

	/**
	 * 選んでいる場所に置けるか。足せない場所・それ自身の中・移動で元と同じフォルダー (何も変わらない) には置かない。
	 * 同じフォルダーへのコピーは、サーバーが番号を付けて写すので置ける。
	 */
	export function canPlaceAt(
		op: TransferOp,
		source: { shareId: number; dirPath: string; targets: Pick<ShareTarget, 'path' | 'isDir'>[] },
		picked: PickedDir | null
	): boolean {
		if (picked === null || !accessAtLeast(picked.access, 'add')) return false;
		if (picked.shareId !== source.shareId) return true;
		const intoItself = source.targets.some(
			({ path, isDir }) => isDir && (picked.path === path || picked.path.startsWith(`${path}/`))
		);
		if (intoItself) return false;
		return !(op === 'move' && picked.path === source.dirPath);
	}
</script>

<script lang="ts">
	/**
	 * 移動・コピー (→ docs/ui.md「共有の中の画面」)。置き先を選び、同じ名前があれば「上書き」「番号を付ける」「飛ばす」を選ばせる。
	 * 始めたら裏で続く処理になるので、進み具合はルートのレイアウトの欄 (`share-jobs-panel.svelte`) に任せて閉じる。
	 */
	import { client } from '#lib/api/client.ts';
	import { MESSAGES } from '#lib/api/errors.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { formatNumber } from '#lib/format.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { jobLabel, shareJobs } from '#lib/share-jobs.svelte.ts';
	import { lastSegment } from '#lib/share-ops.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import ShareDirPicker from './share-dir-picker.svelte';

	type ShareResponse = components['schemas']['ShareResponse'];
	type OnConflict = components['schemas']['OnConflict'];
	type TransferConflict = components['schemas']['TransferConflict'];
	type ListedAs = components['schemas']['ListedAs'];

	let {
		open = $bindable(),
		op,
		shareId,
		dirPath,
		targets,
		shares,
		onstarted,
		ondone
	}: {
		open: boolean;
		op: TransferOp;
		/** 動かす・写すものの共有と、それの入っているフォルダー。 */
		shareId: number;
		dirPath: string;
		targets: ShareTarget[];
		shares: ShareResponse[];
		/** 動かし・写し始めたとき。 */
		onstarted?: () => void;
		/** 処理が終わった後の画面の更新。 */
		ondone: () => void | Promise<void>;
	} = $props();

	let picked = $state<PickedDir | null>(null);
	let conflict = $state<{
		entries: TransferConflict[];
		trash: boolean;
		listed: ListedAs[];
	} | null>(null);
	let busy = $state<OnConflict | 'check' | null>(null);
	const errorDialog = new ErrorDialogState();

	// 足せる場所なら今いるフォルダーから、足せなければ共有の一覧から始める。
	let start = $derived(
		shares.some((share) => share.id === shareId && accessAtLeast(share.access, 'add'))
			? { shareId, path: dirPath }
			: null
	);

	let placeable = $derived(canPlaceAt(op, { shareId, dirPath, targets }, picked));
	let destName = $derived(picked === null ? '' : lastSegment(picked.path, picked.shareName));

	let conflictNames = $derived(conflict?.entries.map((entry) => entry.name) ?? []);
	let title = $derived.by(() => {
		if (targets.length > 1) {
			const count = formatNumber(targets.length);
			return op === 'move'
				? m.shares_move_title_many({ count })
				: m.shares_copy_title_many({ count });
		}
		const name = targets[0]?.name ?? '';
		return op === 'move' ? m.shares_move_title({ name }) : m.shares_copy_title({ name });
	});

	$effect.pre(() => {
		if (open) {
			conflict = null;
		}
	});

	function body(dest: PickedDir, onConflict?: OnConflict) {
		const to = { shareId: dest.shareId, path: dest.path };
		const from = { shareId, paths: targets.map((target) => target.path) };
		return onConflict === undefined ? { op, from, to } : { op, from, to, onConflict };
	}

	async function check() {
		if (!placeable || busy !== null || picked === null) return;
		const dest = picked;
		busy = 'check';
		try {
			const result = await errorDialog.attempt(() =>
				client.POST('/api/v1/shares/transfer/check', { body: body(dest) })
			);
			// 確かめている間に窓を閉じた・行き先を選び直したなら、実行しない。
			if (result?.data == null || !open || picked !== dest) return;
			const checked = result.data;
			// 移動は同じディスクの中なら場所を変えるだけなので、空きはコピーでだけ見る (サーバーと同じ)。
			if (op === 'copy' && checked.totalBytes > checked.availableBytes) {
				errorDialog.show(MESSAGES.insufficient_storage());
				return;
			}
			if (checked.conflicts.length > 0) {
				conflict = {
					entries: checked.conflicts,
					trash: checked.trash,
					listed: checked.listed
				};
				return;
			}
		} finally {
			busy = null;
		}
		await begin('rename');
	}

	async function begin(onConflict: OnConflict) {
		if ((busy !== null && busy !== 'check') || picked === null) return;
		const dest = picked;
		busy = onConflict;
		try {
			const result = await errorDialog.attempt(() =>
				client.POST('/api/v1/shares/transfer', {
					body: body(dest, onConflict) as components['schemas']['TransferRequest']
				})
			);
			if (result?.data == null) return;
			shareJobs.track(result.data.jobId, op, jobLabel(op, targets), ondone);
			onstarted?.();
			open = false;
		} finally {
			busy = null;
		}
	}
</script>

<Dialog.Root bind:open>
	<Dialog.Content
		class={conflict === null ? 'flex max-h-4/5 flex-col gap-0 p-0 sm:max-w-lg' : 'sm:max-w-lg'}
		showCloseButton={busy === null}
		escapeKeydownBehavior={busy !== null ? 'ignore' : 'close'}
		interactOutsideBehavior={busy !== null ? 'ignore' : 'close'}
	>
		{#if conflict === null}
			<Dialog.Header class="border-b p-4 text-left">
				<Dialog.Title>
					{title}
				</Dialog.Title>
			</Dialog.Header>
			<ShareDirPicker
				{shares}
				{start}
				disabledPaths={{
					shareId,
					paths: targets.filter((target) => target.isDir).map((target) => target.path)
				}}
				onpick={(dir) => (picked = dir)}
			/>
			{#if picked !== null && !accessAtLeast(picked.access, 'add')}
				<p class="border-t bg-muted/40 px-4 py-3 text-xs text-muted-foreground">
					{m.shares_picker_cannot_add()}
				</p>
			{/if}
			<!-- 中身に余白 (p-0) を持たせていないので、Dialog.Footer の負の余白を打ち消す (dir-picker.svelte と同じ)。 -->
			<Dialog.Footer class="mx-0 mb-0 bg-muted/40">
				<Button
					type="button"
					variant="outline"
					disabled={busy !== null}
					onclick={() => (open = false)}
				>
					{m.action_cancel()}
				</Button>
				<LoadingButton type="button" loading={busy !== null} disabled={!placeable} onclick={check}>
					{op === 'move' ? m.shares_move_submit() : m.shares_copy_submit()}
				</LoadingButton>
			</Dialog.Footer>
		{:else}
			<Dialog.Header>
				<Dialog.Title>
					{conflictNames.length > 1
						? m.shares_conflict_title_many({
								folder: destName,
								count: formatNumber(conflictNames.length)
							})
						: m.shares_conflict_title({ folder: destName, name: conflictNames[0] ?? '' })}
				</Dialog.Title>
			</Dialog.Header>
			{const canOverwrite = $derived(picked !== null && accessAtLeast(picked.access, 'all'))}
			{#if canOverwrite || conflictNames.length > 1}
				<Dialog.Body class="flex flex-col gap-2">
					{#if conflictNames.length > 1}
						<ul class="list-disc pl-5 text-sm">
							{#each conflictNames as name (name)}
								<li class="wrap-anywhere">{name}</li>
							{/each}
						</ul>
					{/if}
					{#if canOverwrite}
						<p class="text-muted-foreground">
							{#if !conflict.trash}
								{m.shares_conflict_overwrite_permanent()}
							{:else if conflictNames.length > 1}
								{m.shares_conflict_overwrite_trash_many({
									count: formatNumber(conflictNames.length)
								})}
							{:else}
								{m.shares_conflict_overwrite_trash({ name: conflictNames[0] ?? '' })}
							{/if}
						</p>
					{/if}
					{#if canOverwrite && conflict.listed.length > 0}
						<div class="flex flex-col gap-2 text-sm">
							<p>{m.shares_conflict_listed_note()}</p>
							<ul class="list-disc pl-5">
								{#each conflict.listed as listed (listed.contentId)}
									<li class="wrap-anywhere">{listed.title}</li>
								{/each}
							</ul>
						</div>
					{/if}
				</Dialog.Body>
			{/if}
			<Dialog.Footer>
				<Button
					type="button"
					variant="outline"
					disabled={busy !== null}
					onclick={() => (open = false)}
				>
					{m.action_cancel()}
				</Button>
				<LoadingButton
					type="button"
					variant="outline"
					loading={busy === 'skip'}
					disabled={busy !== null}
					onclick={() => begin('skip')}
				>
					{m.shares_conflict_skip()}
				</LoadingButton>
				<LoadingButton
					type="button"
					variant="outline"
					loading={busy === 'rename'}
					disabled={busy !== null}
					onclick={() => begin('rename')}
				>
					{m.shares_conflict_rename()}
				</LoadingButton>
				<!-- 上書きは置き先で「フルアクセス」の人にだけ出す (サーバーも同じ判定で断る)。 -->
				{#if canOverwrite}
					<LoadingButton
						type="button"
						variant="destructive"
						loading={busy === 'overwrite'}
						disabled={busy !== null}
						onclick={() => begin('overwrite')}
					>
						{m.shares_conflict_overwrite()}
					</LoadingButton>
				{/if}
			</Dialog.Footer>
		{/if}
	</Dialog.Content>
</Dialog.Root>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
