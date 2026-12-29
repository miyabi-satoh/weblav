<script lang="ts">
	import BookOpenIcon from '@lucide/svelte/icons/book-open';
	import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import type { ContentViewHref } from '#lib/content-view-href.ts';
	import * as m from '#lib/paraglide/messages.js';

	/** ⋮ メニュー (`RowActionsMenu`) の、コンテンツを閲覧画面で開く項目。`view` は `contentViewHref()` の戻り値。 */
	let { view }: { view: ContentViewHref } = $props();
</script>

<DropdownMenu.Item>
	{#snippet child({ props })}
		<!-- eslint-disable svelte/no-navigation-without-resolve -- contentViewHref() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
		<a
			href={view.href}
			target={view.external ? '_blank' : undefined}
			rel={view.external ? 'external noopener noreferrer' : undefined}
			{...props}
		>
			{#if view.external}<ExternalLinkIcon />{:else}<BookOpenIcon />{/if}
			{m.contents_menu_view()}
		</a>
		<!-- eslint-enable svelte/no-navigation-without-resolve -->
	{/snippet}
</DropdownMenu.Item>
