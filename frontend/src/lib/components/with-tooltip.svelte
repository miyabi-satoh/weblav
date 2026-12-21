<script lang="ts">
	import type { Snippet } from 'svelte';
	import * as Tooltip from '#lib/components/ui/tooltip/index.ts';
	import { onDarkTooltipClasses, tooltipProviderProps, tooltipText } from '#lib/tooltip.ts';

	/**
	 * 中の操作 (ボタン・リンク・メニューの開き口) に、ポインターを合わせたときとキーボードでフォーカスしたときのツールチップを付ける
	 * (→ docs/ui.md「ツールチップ」)。中の要素は `child` の `props` を受けて広げる。
	 */
	let {
		label,
		shortcut,
		disabled = false,
		onDark = false,
		child
	}: {
		/** そのボタンの名前 (読み上げ名と同じ語)。 */
		label: string;
		/** キーボードのショートカット。名前の後に半角の括弧で添える。 */
		shortcut?: string;
		/** 見えるラベルが出ている幅など、出さない間は真にする。 */
		disabled?: boolean;
		/** 黒い地のビューアーの中に置く。 */
		onDark?: boolean;
		child: Snippet<[{ props: Record<string, unknown> }]>;
	} = $props();
</script>

<!-- Provider は1つずつ持たせる (shadcn/ui の React 版の Tooltip と同じ)。部品を単独で描くテストでも、ルートの Provider なしで描けるようにするため。 -->
<Tooltip.Provider {...tooltipProviderProps}>
	<Tooltip.Root {disabled}>
		<Tooltip.Trigger>
			{#snippet child({ props })}
				{@render renderChild({ props })}
			{/snippet}
		</Tooltip.Trigger>
		<!-- bits-ui は中身に role を付けないので、WAI-ARIA のツールチップの形 (role="tooltip") にする。 -->
		<Tooltip.Content
			role="tooltip"
			class={['wrap-anywhere', onDark && onDarkTooltipClasses.content]}
			arrowClasses={onDark ? onDarkTooltipClasses.arrow : undefined}
		>
			{tooltipText(label, shortcut)}
		</Tooltip.Content>
	</Tooltip.Root>
</Tooltip.Provider>

{#snippet renderChild({ props }: { props: Record<string, unknown> })}
	{@render child({ props })}
{/snippet}
