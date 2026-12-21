<script lang="ts">
	import type { Snippet } from 'svelte';
	import EllipsisVerticalIcon from '@lucide/svelte/icons/ellipsis-vertical';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { actionMenuTriggerClass } from '#lib/table-columns.ts';
	import WithTooltip from '#lib/components/with-tooltip.svelte';

	/**
	 * 一覧の行末と見出しの段の ⋮ メニュー。項目は `DropdownMenu.Item` を children で渡す。
	 * `name` は行か見出しの名前。何のメニューかが読み上げで分かるよう、ボタンの名前に入れる (→ docs/ui.md「UI 全般」)。
	 */
	let { name, children }: { name: string; children: Snippet } = $props();
</script>

<DropdownMenu.Root>
	<!-- data-row-actions は、行を動かした後にこのボタンへフォーカスを戻すための目印。 -->
	<!-- ツールチップは操作の語だけにし、どの行のものかは読み上げ名で渡す (→ docs/ui.md「ツールチップ」)。 -->
	<WithTooltip label={m.common_actions_tooltip()}>
		{#snippet child({ props })}
			<DropdownMenu.Trigger
				{...props}
				data-row-actions
				aria-label={m.common_row_actions({ name })}
				class={actionMenuTriggerClass}
			>
				<EllipsisVerticalIcon class="size-4" />
			</DropdownMenu.Trigger>
		{/snippet}
	</WithTooltip>
	<DropdownMenu.Content align="end">
		{@render children()}
	</DropdownMenu.Content>
</DropdownMenu.Root>
