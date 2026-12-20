<script lang="ts">
	import PencilIcon from '@lucide/svelte/icons/pencil';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import * as m from '#lib/paraglide/messages.js';

	/**
	 * ⋮ メニュー (`RowActionsMenu`) の「編集ページ」の項目。編集ページへのリンクにする。
	 * `href` は呼び出し側で `resolve()` を通したもの。`ariaLabel` は、項目の名前だけでは何の編集か分からないときに渡す。
	 */
	let { href, ariaLabel }: { href: string; ariaLabel?: string } = $props();
</script>

<DropdownMenu.Item>
	{#snippet child({ props })}
		<!-- eslint-disable svelte/no-navigation-without-resolve -- 呼び出し側で resolve() を使う。 -->
		<a {href} {...props} aria-label={ariaLabel}>
			<PencilIcon />{m.action_edit_page()}
		</a>
		<!-- eslint-enable svelte/no-navigation-without-resolve -->
	{/snippet}
</DropdownMenu.Item>
