<script lang="ts">
	import { onMount } from 'svelte';
	import { refreshAll } from '$app/navigation';
	import { toast } from 'svelte-sonner';
	import * as m from '#lib/paraglide/messages.js';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { formatNumber } from '#lib/format.ts';
	import {
		jobErrorMessage,
		jobFailedTitle,
		jobProgressRatio,
		jobProgressText,
		type DeleteRetry,
		shareJobs
	} from '#lib/share-jobs.svelte.ts';
	import type { ShareTarget } from '#lib/share-ops.ts';
	import ShareDeleteDialog from '#lib/components/share-ops/share-delete-dialog.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import { Progress } from '#lib/components/ui/progress/index.ts';

	/**
	 * 共有の中のコピー・移動・削除の進み具合 (→ docs/ui.md「共有の中の画面」)。
	 * ルートのレイアウトに置き、画面を移っても出し続ける。1秒たっても終わらないものだけを出す。
	 */
	let {
		userId,
		bottomOffset
	}: {
		/** ログインしている人。ログインしている間だけ、読み込み直す前から走っている処理を拾う。 */
		userId: number | undefined;
		/** 画面の下に固定した帯の高さ。欄をその上に出す。 */
		bottomOffset: number;
	} = $props();

	const errorDialog = new ErrorDialogState();
	// 続けて失敗しても前のものを上書きしないよう、閉じるたびに次を出す。
	type Failure = { message: string; title: string };
	const failures: Failure[] = [];

	function showFailure(failure: Failure) {
		if (errorDialog.open) failures.push(failure);
		else errorDialog.show(failure.message, failure.title);
	}

	function showNextFailure() {
		const next = failures.shift();
		if (next !== undefined) errorDialog.show(next.message, next.title);
	}
	// ごみ箱に入らなかった削除を、元に戻せない削除として確かめ直す順番待ち。
	const retries: DeleteRetry[] = [];
	// 確かめ直しの窓の部品は、一度出したら置いたままにする。窓を閉じたときに外すと、
	// 削除に失敗して部品の中で出したエラーの窓も一緒に消えるため。
	let retry = $state<DeleteRetry | null>(null);
	let retryTargets = $state<ShareTarget[] | null>(null);

	function showNextRetry() {
		const next = retries.shift();
		if (next === undefined) return;
		retry = next;
		retryTargets = next.targets;
	}

	onMount(() => {
		shareJobs.onfinish = ({ job, subject, deleteRetry }) => {
			if (job.state === 'failed' && job.error === 'trash_unavailable' && deleteRetry) {
				// 選んだ順に消し、失敗した所で止まるので、もう消えたものを除いた残りを確かめ直す。
				retries.push({ ...deleteRetry, targets: deleteRetry.targets.slice(job.doneItems) });
				if (retryTargets === null) showNextRetry();
				return;
			}
			const error = jobErrorMessage(job);
			if (error !== undefined) {
				showFailure({ message: error, title: jobFailedTitle(job.op, subject) });
				return;
			}
			// 飛ばしたものは置き先を見ても分からないので、件数を知らせる。
			if (job.state === 'succeeded' && job.skipped > 0) {
				toast.success(m.shares_job_skipped({ count: formatNumber(job.skipped) }));
			}
		};
		shareJobs.onlost = () => {
			// どれが途中だったかは分からず同じ文になるので、いくつあっても1度だけ出す。
			const title = m.shares_job_lost_title();
			if (errorDialog.open && errorDialog.title === title) return;
			if (failures.some((failure) => failure.title === title)) return;
			showFailure({ message: m.shares_job_lost_description(), title });
		};
		return () => {
			shareJobs.onfinish = undefined;
			shareJobs.onlost = undefined;
		};
	});

	// ログインしたら拾う。拾ったものは誰が始めたか分からないので、終わったら今の画面を取り直す。
	$effect(() => {
		if (userId !== undefined) void shareJobs.resume(userId, () => refreshAll());
	});
</script>

{#if shareJobs.visible.length > 0}
	<!-- 下の再生のバーに重ならないよう、その高さだけ上げる。 -->
	<section
		aria-label={m.shares_jobs_panel_label()}
		class="fixed inset-x-4 z-40 flex flex-col gap-3 rounded-lg border bg-background p-4 shadow-lg sm:right-6 sm:left-auto sm:w-96"
		style:bottom={`${bottomOffset + 16}px`}
	>
		{#each shareJobs.visible as tracked (tracked.job.id)}
			{const progress = $derived(jobProgressText(tracked.job))}
			<div class="flex flex-col gap-2">
				<div class="flex items-start gap-3">
					<p class="min-w-0 flex-1 text-sm wrap-anywhere" role="status">{tracked.label}</p>
					<LoadingButton
						type="button"
						variant="outline"
						size="sm"
						loading={tracked.cancelling}
						onclick={() => shareJobs.cancel(tracked.job.id)}
					>
						{m.action_stop()}
					</LoadingButton>
				</div>
				<Progress
					class="h-1.5"
					aria-label={tracked.label}
					value={Math.round(jobProgressRatio(tracked.job) * 100)}
				/>
				{#if progress !== ''}
					<p class="text-xs text-muted-foreground">{progress}</p>
				{/if}
			</div>
		{/each}
	</section>
{/if}

<ErrorDialog
	bind:open={
		() => errorDialog.open,
		(open) => {
			errorDialog.open = open;
			if (!open) showNextFailure();
		}
	}
	message={errorDialog.message}
	title={errorDialog.title}
/>

{#if retry}
	<ShareDeleteDialog
		bind:targets={
			() => retryTargets,
			(targets) => {
				retryTargets = targets;
				if (targets === null) showNextRetry();
			}
		}
		shareId={retry.shareId}
		ondone={retry.ondone}
		forcePermanent
	/>
{/if}
