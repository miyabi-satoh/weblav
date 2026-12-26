<script lang="ts">
	import { SvelteSet } from 'svelte/reactivity';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { client } from '#lib/api/client.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { formatByteSize, formatDateTime, formatNumber } from '#lib/format.ts';
	import { listClass, listItemClass } from '#lib/list-row.ts';
	import {
		adminEmptyTextClass,
		adminListBandClass,
		adminListRowGutterClass,
		adminPageClass,
		adminPageHeaderClass,
		adminTableBandClass,
		pageHeadingTextClass
	} from '#lib/page-layout.ts';
	import { withQuery } from '#lib/href.ts';
	import {
		OP_CATEGORIES,
		isBulkOperation,
		opCategoryLabel,
		opFieldLines,
		opLabel,
		opPlaces,
		opResultLabel
	} from '#lib/operations.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import { fitColumnClass } from '#lib/table-columns.ts';
	import { LatestRequest } from '#lib/latest-request.ts';
	import * as m from '#lib/paraglide/messages.js';
	import * as Select from '#lib/components/ui/select/index.ts';
	import * as Table from '#lib/components/ui/table/index.ts';
	import BrowseSelectTrigger from '#lib/components/browse-select-trigger.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import OperationNames from '#lib/components/operation-names.svelte';
	import SeparatedText from '#lib/components/separated-text.svelte';
	import type { components } from '#lib/api/schema.js';
	import type { PageProps } from './$types';

	type Operation = components['schemas']['OperationResponse'];

	// 操作の記録 (→ docs/ui.md「UI 全般」)。誰がいつ何に何をしたかを新しい順に並べる。
	let { data }: PageProps = $props();

	/** 絞り込みの「すべて」の値。Select の値は文字列なので、空を「絞り込まない」に充てる。 */
	const ALL = '';

	let categoryValue = $derived(data.filters.category ?? ALL);
	let userValue = $derived(data.filters.userId === undefined ? ALL : String(data.filters.userId));
	let userLabel = $derived(
		data.users.find((user) => String(user.id) === userValue)?.username ?? m.common_filter_all()
	);

	function filterHref(category: string, user: string): string {
		return withQuery(resolve('admin/operations'), {
			...(category === ALL ? {} : { category }),
			...(user === ALL ? {} : { user })
		});
	}

	/** 共有の中の操作の件数と大きさ。ほかの操作には無い。 */
	function countParts(operation: Operation): string[] {
		// まとめて扱ったものは、件数の行で名前を開く。終わるまで件数の分からないものは、選んだ数を出す。
		const count =
			operation.itemCount ?? (isBulkOperation(operation) ? operation.paths.length : null);
		return [
			count == null ? '' : m.common_item_count({ count: formatNumber(count) }),
			operation.byteCount == null ? '' : formatByteSize(operation.byteCount)
		].filter((part) => part !== '');
	}

	/** 扱ったものの名前を開いている記録の id。 */
	const expanded = new SvelteSet<number>();

	let more = $state<Operation[]>([]);
	let nextBefore = $state<number | null>(null);
	let loadingMore = $state(false);
	const errorDialog = new ErrorDialogState();
	// 続きを読んでいる間に絞り込みを変えると、前の絞り込みの続きが後から届く。足さずに捨てる。
	const moreRequests = new LatestRequest();

	// 画面を開き直したら、足した分を捨てて最初の1回分からにする。
	$effect.pre(() => {
		nextBefore = data.operations.nextBefore ?? null;
		more = [];
		moreRequests.invalidate();
		loadingMore = false;
	});

	let items = $derived([...data.operations.items, ...more]);

	async function loadMore() {
		if (loadingMore || nextBefore === null) return;
		loadingMore = true;
		const before = nextBefore;
		const isLatest = moreRequests.begin();
		const pending = client.GET('/api/v1/admin/operations', {
			params: { query: { ...data.filters, before } }
		});
		// 最新かを確かめてから結果を扱う。前の絞り込みの続きが失敗しても、今の画面にエラーを出さないため。
		await pending.catch(() => {});
		if (!isLatest()) return;
		const result = await errorDialog.attempt(() => pending);
		if (result?.data) {
			more = [...more, ...result.data.items];
			nextBefore = result.data.nextBefore ?? null;
		}
		loadingMore = false;
	}

	/** 対象とは別に出す件数と大きさ。まとめて扱ったものは、対象の下の行 (`OperationNames`) に出すので空にする。 */
	function separateCountParts(operation: Operation): string[] {
		return isBulkOperation(operation) ? [] : countParts(operation);
	}
</script>

{#snippet resultMark(operation: Operation)}
	{const result = $derived(opResultLabel(operation))}
	{#if result}
		<span class={operation.result === 'failed' ? 'text-destructive' : 'text-muted-foreground'}>
			{result}
		</span>
	{/if}
{/snippet}

{#snippet targetLines(operation: Operation)}
	{const places = $derived(opPlaces(operation))}
	{#if places}
		{const place = $derived(
			places.to === undefined ? places.from : `${places.from} → ${places.to}`
		)}
		<span class="text-xs wrap-anywhere md:text-sm">{place}</span>
		{#if places.names}
			<OperationNames
				{place}
				names={places.names}
				counts={countParts(operation)}
				bind:open={
					() => expanded.has(operation.id),
					(open) => (open ? expanded.add(operation.id) : expanded.delete(operation.id))
				}
			/>
		{/if}
	{/if}
	{#each opFieldLines(operation.fields ?? []) as line, index (index)}
		<span class="text-xs wrap-anywhere text-muted-foreground">{line}</span>
	{/each}
{/snippet}

<svelte:head>
	<title>{pageTitle(m.admin_operations_nav_title())}</title>
</svelte:head>

<div class={adminPageClass}>
	<div class={adminPageHeaderClass}>
		<h1 class={pageHeadingTextClass}>{m.admin_operations_nav_title()}</h1>
	</div>

	<!-- 種類と、操作した人で絞り込む (GitHub・Google Workspace の監査ログと同じ2つ)。 -->
	<div class="flex flex-wrap gap-2 pb-4">
		<Select.Root
			type="single"
			bind:value={
				() => categoryValue,
				(next) =>
					// eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」)
					goto(filterHref(next, userValue))
			}
		>
			<BrowseSelectTrigger
				label={m.admin_operations_filter_category_label()}
				value={
					data.filters.category === undefined
						? m.common_filter_all()
						: opCategoryLabel(data.filters.category)
				}
				highlighted={categoryValue !== ALL}
			/>
			<Select.Content>
				<Select.Item value={ALL}>{m.common_filter_all()}</Select.Item>
				{#each OP_CATEGORIES as category (category)}
					<Select.Item value={category}>{opCategoryLabel(category)}</Select.Item>
				{/each}
			</Select.Content>
		</Select.Root>
		<Select.Root
			type="single"
			bind:value={
				() => userValue,
				(next) =>
					// eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」)
					goto(filterHref(categoryValue, next))
			}
		>
			<BrowseSelectTrigger
				label={m.admin_operations_filter_user_label()}
				value={userLabel}
				highlighted={userValue !== ALL}
			/>
			<Select.Content>
				<Select.Item value={ALL}>{m.common_filter_all()}</Select.Item>
				{#each data.users as user (user.id)}
					<Select.Item value={String(user.id)}>{user.username}</Select.Item>
				{/each}
			</Select.Content>
		</Select.Root>
	</div>

	{#if items.length === 0}
		<p class={adminEmptyTextClass}>
			{categoryValue === ALL && userValue === ALL
				? m.admin_operations_empty()
				: m.admin_operations_empty_filtered()}
		</p>
	{:else}
		<!-- スマートフォンの幅: 1件を数段に積む。列に並べると、どれかの列を隠すか横に送ることになるため。 -->
		<ul class={[adminListBandClass, listClass, 'md:hidden']}>
			{#each items as operation (operation.id)}
				<li class={[listItemClass, adminListRowGutterClass, 'flex flex-col gap-0.5 py-3']}>
					<span class="flex flex-wrap items-baseline gap-x-2 text-sm">
						<span class="font-medium">{opLabel(operation.op)}</span>
						<span class="text-muted-foreground">{operation.username}</span>
						{@render resultMark(operation)}
					</span>
					{@render targetLines(operation)}
					<span class="text-xs text-muted-foreground">
						<SeparatedText
							text={[
								formatDateTime(operation.at),
								...(operation.clientIp ? [operation.clientIp] : []),
								...separateCountParts(operation)
							]}
						/>
					</span>
				</li>
			{/each}
		</ul>
		<!-- タブレットより広い幅: 監査ログの多くと同じく列に並べ、いつ・誰が・何を・何にを横に見比べられるようにする。
		     どの列も隠さない。 -->
		<div class={[adminTableBandClass, 'hidden md:block']}>
			<Table.Root>
				<Table.Header>
					<Table.Row>
						<Table.Head class={fitColumnClass}>{m.admin_operations_table_datetime()}</Table.Head>
						<Table.Head class={fitColumnClass}>{m.admin_operations_filter_user_label()}</Table.Head>
						<Table.Head class={fitColumnClass}>{m.admin_operations_table_operation()}</Table.Head>
						<Table.Head>{m.admin_operations_table_target()}</Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each items as operation (operation.id)}
						{const counts = $derived(separateCountParts(operation))}
						<Table.Row>
							<Table.Cell class={[fitColumnClass, 'align-top']}>
								<span class="block text-sm">{formatDateTime(operation.at)}</span>
								{#if operation.clientIp}
									<span class="block text-xs text-muted-foreground">{operation.clientIp}</span>
								{/if}
							</Table.Cell>
							<Table.Cell class={[fitColumnClass, 'align-top']}>{operation.username}</Table.Cell>
							<Table.Cell class={[fitColumnClass, 'align-top']}>
								<span class="block font-medium">{opLabel(operation.op)}</span>
								{@render resultMark(operation)}
							</Table.Cell>
							<Table.Cell class="align-top whitespace-normal">
								<div class="flex flex-col gap-0.5">
									{@render targetLines(operation)}
									{#if counts.length > 0}
										<span class="text-xs text-muted-foreground">
											<SeparatedText text={counts} />
										</span>
									{/if}
								</div>
							</Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		</div>
		{#if nextBefore !== null}
			<div class="pt-4">
				<LoadingButton type="button" variant="outline" loading={loadingMore} onclick={loadMore}>
					{m.admin_operations_more()}
				</LoadingButton>
			</div>
		{/if}
	{/if}
</div>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
