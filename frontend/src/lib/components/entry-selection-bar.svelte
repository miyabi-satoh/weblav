<script lang="ts" generics="Row extends { path: string }">
	import { tick, type Snippet } from 'svelte';
	import { MediaQuery } from 'svelte/reactivity';
	import { bottomBars } from '#lib/bottom-bars.svelte.ts';
	import { browseLayout } from '#lib/browse-layout.svelte.ts';
	import type { EntrySelection } from '#lib/entry-selection.svelte.ts';
	import { formatNumber } from '#lib/format.ts';
	import { browseGutterClass } from '#lib/list-row.ts';
	import { listCountRowClass } from '#lib/page-layout.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Checkbox } from '#lib/components/ui/checkbox/index.ts';
	import ListCountRow from '#lib/components/list-count-row.svelte';

	/**
	 * 一覧の件数の行に、いくつか選んで操作する口を足したもの (→ docs/ui.md「共有の中の画面」)。
	 * 選んでいる間は「すべて選択」と選んだ件数・操作・「完了」の帯に替わり、スクロールしても上に残る。
	 * 狭い幅では、操作だけを画面の下の帯に分ける。
	 */
	let {
		selection,
		rows,
		total,
		shown,
		actions
	}: {
		selection: EntrySelection;
		/** 見えている (絞り込みに残った) 行。「すべて選択」が選ぶもの。 */
		rows: Row[];
		total: number;
		shown?: number;
		/** 選んだ行への操作。`stacked` は画面の下の帯 (アイコンの下に文字) に置くとき。 */
		actions: Snippet<[Row[], boolean]>;
	} = $props();

	// Tailwind の md (48rem)。すべて選択・件数・操作・「完了」が、英語でも1段に収まる幅。
	const mdUp = new MediaQuery('min-width: 48rem');

	let picked = $derived(selection.pick(rows));
	let allPicked = $derived(rows.length > 0 && picked.length === rows.length);

	let startButton = $state<HTMLElement | null>(null);
	let allCheckbox = $state<HTMLElement | null>(null);

	// 押したボタンが消えるので、キーボードの操作が続くよう、替わって出たものへフォーカスを移す。
	async function start() {
		selection.start();
		await tick();
		allCheckbox?.focus();
	}

	async function finish() {
		selection.stop();
		await tick();
		startButton?.focus();
	}

	function measureBottomBar(node: HTMLElement) {
		const observer = new ResizeObserver(() => (bottomBars.selection = node.offsetHeight));
		observer.observe(node);
		return () => {
			observer.disconnect();
			bottomBars.selection = 0;
		};
	}
</script>

{#if selection.active}
	<!-- 帯が上に残っている間も一覧との境が分かるよう、下にも線を引く。リストでは一覧の上の線に重ねて1本にし、
	     タイルでは1段目の枠が帯に付かないように間を空ける。 -->
	<div
		class={[
			listCountRowClass,
			browseGutterClass,
			'sticky top-0 z-20 border-y bg-background',
			browseLayout.tile ? 'mb-3' : '-mb-px'
		]}
	>
		<div class="flex min-w-0 items-center gap-4">
			<label class="flex min-h-11 items-center gap-2.5 whitespace-nowrap">
				<Checkbox
					bind:ref={allCheckbox}
					disabled={rows.length === 0}
					bind:checked={() => allPicked, (checked) => selection.setAll(rows, checked)}
					indeterminate={picked.length > 0 && !allPicked}
				/>
				{m.shares_select_all_label()}
			</label>
			<p class="whitespace-nowrap text-muted-foreground" role="status">
				{m.shares_select_count({ count: formatNumber(picked.length) })}
			</p>
		</div>
		<div class="flex items-center gap-1">
			{#if mdUp.current}{@render actions(picked, false)}{/if}
			<Button variant="outline" size="lg" class="ml-2 px-3" onclick={finish}>
				{m.shares_select_done_button()}
			</Button>
		</div>
	</div>
	{#if !mdUp.current}
		<div
			{@attach measureBottomBar}
			class="fixed inset-x-0 z-20 flex border-t bg-background pb-3"
			style:bottom={`${bottomBars.player}px`}
		>
			{@render actions(picked, true)}
		</div>
	{/if}
{:else}
	<ListCountRow {total} {shown}>
		<Button bind:ref={startButton} variant="outline" size="lg" class="px-3" onclick={start}>
			{m.shares_select_button()}
		</Button>
	</ListCountRow>
{/if}
