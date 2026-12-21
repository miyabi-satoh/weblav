<script lang="ts">
	import ListIcon from '@lucide/svelte/icons/list';
	import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { browseLayout } from '#lib/browse-layout.svelte.ts';
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import * as m from '#lib/paraglide/messages.js';

	// 押すと移る先の並べ方を、アイコンとボタンの名前で示す (→ docs/ui.md「UI 全般」)。
	let next = $derived(
		browseLayout.tile
			? { value: 'list' as const, label: m.browse_layout_list_button(), icon: ListIcon }
			: { value: 'tile' as const, label: m.browse_layout_tile_button(), icon: LayoutGridIcon }
	);
</script>

<!-- 閲覧側の一覧をリストとタイルで切り替える1つのボタン。高さと枠は並び順のドロップダウンと揃える。
     名前が押した結果を表すので aria-pressed は付けない (付けると、名前と押した状態の2つで逆のことを言う)。 -->
<WithTooltip label={next.label}>
	{#snippet child({ props })}
		<Button
			{...props}
			variant="outline"
			class="h-14 w-12 border-input text-muted-foreground"
			aria-label={next.label}
			onclick={() => (browseLayout.value = next.value)}
		>
			<next.icon class="size-5" strokeWidth={1.8} />
		</Button>
	{/snippet}
</WithTooltip>
