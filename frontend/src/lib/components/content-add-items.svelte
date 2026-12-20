<script lang="ts">
	/** 閲覧の画面から追加するコンテンツの種別の項目。ホームの「追加」とグループの見出しの⋮で共有する。 */
	import * as m from '#lib/paraglide/messages.js';
	import type { components } from '#lib/api/schema.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';

	let { onSelect }: { onSelect: (type: components['schemas']['ContentType']) => void } = $props();
</script>

<DropdownMenu.Item onSelect={() => onSelect('link')}>
	{m.contents_add_link_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => onSelect('folder')}>
	{m.contents_add_shortcut_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => onSelect('group')}>
	{m.contents_add_group_menu()}
</DropdownMenu.Item>
