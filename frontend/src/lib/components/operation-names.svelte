<script lang="ts">
	import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
	import SeparatedText from '#lib/components/separated-text.svelte';

	// 操作の記録の、まとめて扱ったものの件数の行。押すと、その場で名前を1行に1つずつ並べる
	// (→ docs/ui.md「UI 全般」)。
	let {
		place,
		names,
		counts,
		open = $bindable()
	}: {
		/** どこからどこへの操作か。件数だけではどの記録か分からないので、読み上げの名前に使う。 */
		place: string;
		names: string[];
		/** 件数と大きさ。 */
		counts: string[];
		open: boolean;
	} = $props();

	let boxHeight = $state(0);
	let listHeight = $state(0);
	// 全部見えている一覧に、キーボードの止まり先を増やさない。
	let scrollable = $derived(listHeight > boxHeight);
</script>

<details bind:open>
	<!-- 開閉の印は自前で置く。summary を flex にすると既定の三角が消えるため。
	     押せる範囲は、小さいボタン (button.svelte の sm) と同じ広げ方で 44px にする。 -->
	<summary
		class="relative flex h-7 w-fit items-center gap-1 text-xs text-muted-foreground select-none after:absolute after:-inset-x-2 after:-inset-y-2 hover:text-foreground"
	>
		<ChevronRightIcon
			class={['size-3.5 shrink-0 transition-transform', open && 'rotate-90']}
			strokeWidth={1.8}
		/>
		<span><SeparatedText text={counts} /></span>
		<span class="sr-only">{place}</span>
	</summary>
	<!-- 名前は何千件にもなるので、開いた記録の分だけ描く。 -->
	{#if open}
		<!-- 端まで送ったらページが続けて動くよう、overscroll は止めない。
		     relative は、summary の広げた押せる範囲より上に置くため。
		     スクロールする要素はキーボードで送れるようフォーカス可能にする必要があり、正当な tabindex。 -->
		<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
		<div
			bind:clientHeight={boxHeight}
			tabindex={scrollable ? 0 : undefined}
			role="region"
			aria-label={place}
			class="relative mb-1 ml-1.5 peek-list-height overflow-y-auto border-l pl-3 text-xs md:text-sm"
		>
			<ul bind:offsetHeight={listHeight}>
				{#each names as name, index (index)}
					<!-- 折り返した続きを字下げし、次の名前と見分けられるようにする。 -->
					<li class="pl-4 -indent-4 wrap-anywhere">{name}</li>
				{/each}
			</ul>
		</div>
	{/if}
</details>
